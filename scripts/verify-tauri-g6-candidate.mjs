import { execFileSync } from 'node:child_process'
import { mkdir, rm } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { validateMigrationReceipt, verifyRustRelease } from '../tools/verify-rust-release.mjs'

const ALLOWED_REPOSITORY = 'seuput-inc/seuoffice'
const G6_WORKFLOW_PATH = '.github/workflows/seuoffice-migration.yml'
const ALLOWED_CANDIDATE_WORKFLOWS = new Set([
  '.github/workflows/seuoffice-desktop.yml',
  '.github/workflows/seuoffice-shell.yml',
])
export const APPROVED_BRANCHES = new Set(['main', 'integration/tauri-first-candidate'])
const FORBIDDEN_ARTIFACT_PATTERNS = ['qa-loopback', 'migration-seam', 'g6-loopback-suffix']
const POSITIVE_INT_RE = /^[1-9]\d*$/
const SEMVER_RE = /^\d+\.\d+\.\d+$/
const SHA40_RE = /^[a-f0-9]{40}$/

function defaultExecGh(args) {
  return execFileSync('gh', args, { encoding: 'utf8' })
}

function parseRun(raw, label) {
  let parsed
  try {
    parsed = JSON.parse(raw)
  } catch {
    throw new Error(`failed to parse GitHub Actions API response for ${label}`)
  }
  return parsed
}

function flattenArtifacts(raw, label) {
  const pages = parseRun(raw, `${label} artifacts`)
  if (!Array.isArray(pages)) {
    throw new Error(`unexpected artifact listing for ${label}`)
  }
  return pages.flatMap((page) => (Array.isArray(page?.artifacts) ? page.artifacts : []))
}

function assertNoForbiddenArtifacts(artifacts, label) {
  for (const item of artifacts) {
    const name = String(item?.name || '')
    for (const pattern of FORBIDDEN_ARTIFACT_PATTERNS) {
      if (name.includes(pattern)) {
        throw new Error(`${label} contains non-promotable artifact "${name}"`)
      }
    }
  }
}

function requireSingleLiveArtifact(artifacts, name, label, extraHint = '') {
  const matches = artifacts.filter((item) => item?.name === name)
  if (matches.length !== 1 || matches[0].expired !== false) {
    const hint = extraHint ? ` (${extraHint})` : ''
    throw new Error(`missing, expired, or ambiguous artifact "${name}" in ${label}${hint}`)
  }
  return matches[0]
}

function verifyCandidateProducerRun({
  runId,
  label,
  repo,
  pinnedSha,
  branchSet,
  execGh,
  expectedWorkflow = null,
  expectedBranch = null,
}) {
  const meta = parseRun(execGh(['api', `repos/${repo}/actions/runs/${runId}`]), `${label} ${runId}`)
  if (
    String(meta.id) !== runId ||
    meta.repository?.full_name !== repo ||
    meta.head_repository?.full_name !== repo ||
    !ALLOWED_CANDIDATE_WORKFLOWS.has(meta.path) ||
    (expectedWorkflow && meta.path !== expectedWorkflow) ||
    meta.event !== 'workflow_dispatch' ||
    meta.status !== 'completed' ||
    meta.conclusion !== 'success' ||
    !branchSet.has(meta.head_branch) ||
    (expectedBranch && meta.head_branch !== expectedBranch) ||
    meta.head_sha !== pinnedSha
  ) {
    throw new Error(
      `${label} ${runId} does not match a completed successful Tauri candidate dispatch on ${repo} at trusted commit ${pinnedSha} and approved branch (got repo=${String(meta.head_repository?.full_name)}, branch=${String(meta.head_branch)}, sha=${String(meta.head_sha)}, path=${String(meta.path)}, conclusion=${String(meta.conclusion)})`,
    )
  }

  const artifacts = flattenArtifacts(
    execGh([
      'api',
      '--paginate',
      '--slurp',
      `repos/${repo}/actions/runs/${runId}/artifacts?per_page=100`,
    ]),
    `${label} ${runId}`,
  )
  assertNoForbiddenArtifacts(artifacts, `${label} ${runId}`)
  requireSingleLiveArtifact(artifacts, 'rust-bundle-win', `${label} ${runId}`)
  requireSingleLiveArtifact(artifacts, 'rust-bundle-mac', `${label} ${runId}`)
  return meta
}

/**
 * Verify a G6-tested Tauri candidate run against the trusted release commit
 * (`expectedSha`, anchored to `GITHUB_SHA`), approved repository, approved
 * workflows, and approved branches, then (unless preflight=true) download its
 * exact 14 release files into `output` after recomputing every SHA-256 and feed
 * SHA-512 digest against the G6 receipt and bundle manifests.
 */
export async function verifyTauriG6Candidate({
  repo,
  version,
  expectedSha = '',
  sourceSha = '',
  candidateRun,
  g6Run,
  workDir,
  output = '',
  preflight = false,
  allowedBranches = APPROVED_BRANCHES,
  execGh = defaultExecGh,
}) {
  if (repo !== ALLOWED_REPOSITORY) {
    throw new Error(`release repository must be ${ALLOWED_REPOSITORY}, got "${repo || ''}"`)
  }
  if (expectedSha && sourceSha && expectedSha !== sourceSha) {
    throw new Error(`expectedSha (${expectedSha}) disagrees with sourceSha (${sourceSha})`)
  }
  const pinnedSha = expectedSha || sourceSha || ''
  if (
    !SEMVER_RE.test(version || '') ||
    !SHA40_RE.test(pinnedSha) ||
    !POSITIVE_INT_RE.test(candidateRun || '') ||
    !POSITIVE_INT_RE.test(g6Run || '') ||
    candidateRun === g6Run ||
    !workDir ||
    (!preflight && !output)
  ) {
    throw new Error(
      'invalid arguments: expected repo, x.y.z version, 40-hex expectedSha, distinct positive candidateRun and g6Run, workDir, and output (unless preflight)',
    )
  }

  const branchSet =
    allowedBranches instanceof Set
      ? allowedBranches
      : new Set(Array.isArray(allowedBranches) ? allowedBranches : [])
  if (branchSet.size === 0 || [...branchSet].some((b) => !APPROVED_BRANCHES.has(b))) {
    throw new Error('allowedBranches must be a non-empty subset of approved branches')
  }

  // 1. Validate the G6 migration workflow run against the trusted expectedSha,
  // approved repository, approved workflow path, and approved branch.
  const g6Meta = parseRun(execGh(['api', `repos/${repo}/actions/runs/${g6Run}`]), `g6_run ${g6Run}`)
  if (
    String(g6Meta.id) !== g6Run ||
    g6Meta.repository?.full_name !== repo ||
    g6Meta.head_repository?.full_name !== repo ||
    g6Meta.path !== G6_WORKFLOW_PATH ||
    g6Meta.event !== 'workflow_dispatch' ||
    g6Meta.status !== 'completed' ||
    g6Meta.conclusion !== 'success' ||
    !branchSet.has(g6Meta.head_branch) ||
    g6Meta.head_sha !== pinnedSha
  ) {
    throw new Error(
      `g6_run ${g6Run} does not match a completed successful ${G6_WORKFLOW_PATH} dispatch on ${repo} at trusted commit ${pinnedSha} and approved branch (got repo=${String(g6Meta.head_repository?.full_name)}, branch=${String(g6Meta.head_branch)}, sha=${String(g6Meta.head_sha)}, path=${String(g6Meta.path)}, conclusion=${String(g6Meta.conclusion)})`,
    )
  }

  const g6Artifacts = flattenArtifacts(
    execGh([
      'api',
      '--paginate',
      '--slurp',
      `repos/${repo}/actions/runs/${g6Run}/artifacts?per_page=100`,
    ]),
    `g6_run ${g6Run}`,
  )
  assertNoForbiddenArtifacts(g6Artifacts, `g6_run ${g6Run}`)
  const hasBaselineOnly =
    g6Artifacts.some((item) => item?.name === 'migration-baseline') &&
    !g6Artifacts.some((item) => item?.name === 'rust-migration-receipt')
  requireSingleLiveArtifact(
    g6Artifacts,
    'rust-migration-receipt',
    `g6_run ${g6Run}`,
    hasBaselineOnly
      ? 'migration-baseline is non-promotable and cannot replace rust-migration-receipt'
      : 'a promotable G6 receipt is required',
  )

  // 2. Validate the candidate bundle producer run against the trusted
  // expectedSha, approved repository, approved workflows, and approved branch.
  const candidateMeta = verifyCandidateProducerRun({
    runId: candidateRun,
    label: 'candidate_run',
    repo,
    pinnedSha,
    branchSet,
    execGh,
  })

  // 3. Download the G6 receipt into a clean working directory and validate it
  // against the trusted expectedSha (never trusting an arbitrary run head_sha).
  await rm(workDir, { recursive: true, force: true })
  const receiptDir = join(workDir, 'g6-receipt')
  await mkdir(receiptDir, { recursive: true })
  execGh([
    'run',
    'download',
    g6Run,
    '--repo',
    repo,
    '--name',
    'rust-migration-receipt',
    '--dir',
    receiptDir,
  ])

  const receiptCheck = await validateMigrationReceipt({
    receiptDir,
    version,
    sourceSha: pinnedSha,
    candidateDefinitionSha: pinnedSha,
    g6DefinitionSha: pinnedSha,
    candidateRunId: candidateRun,
    g6RunId: g6Run,
  })

  // 3b. Bind next_run provenance against GitHub Actions API too (P0-3), whether
  // co-bundled with candidate_run or produced in a separate run.
  if (receiptCheck.next.runId === candidateRun) {
    if (
      candidateMeta.path !== receiptCheck.next.workflow ||
      candidateMeta.head_branch !== receiptCheck.next.branch
    ) {
      throw new Error(
        `co-bundled next_run ${candidateRun} provenance disagrees with candidate_run metadata`,
      )
    }
  } else {
    verifyCandidateProducerRun({
      runId: receiptCheck.next.runId,
      label: 'next_run',
      repo,
      pinnedSha,
      branchSet,
      execGh,
      expectedWorkflow: receiptCheck.next.workflow,
      expectedBranch: receiptCheck.next.branch,
    })
  }

  if (preflight) {
    return {
      mode: /** @type {'preflight'} */ ('preflight'),
      repo,
      version,
      sourceSha: pinnedSha,
      expectedSha: pinnedSha,
      candidateRunId: candidateRun,
      candidateDefinitionSha: pinnedSha,
      g6RunId: g6Run,
      g6DefinitionSha: pinnedSha,
      expectedFileCount: receiptCheck.expectedFiles.size,
    }
  }

  // 4. Download both candidate bundles from candidate_run (never rebuilt) and
  // verify every byte's SHA-256 and feed SHA-512 against the trusted expectedSha
  // and G6 receipt before copying to output.
  const candidateRoot = join(workDir, 'candidate')
  for (const artifactName of ['rust-bundle-win', 'rust-bundle-mac']) {
    const dest = join(candidateRoot, artifactName)
    await mkdir(dest, { recursive: true })
    execGh(['run', 'download', candidateRun, '--repo', repo, '--name', artifactName, '--dir', dest])
  }

  const verified = await verifyRustRelease({
    root: candidateRoot,
    output,
    version,
    sourceSha: pinnedSha,
    candidateDefinitionSha: pinnedSha,
    g6DefinitionSha: pinnedSha,
    candidateRunId: candidateRun,
    receiptDir,
    g6RunId: g6Run,
  })

  return {
    mode: /** @type {'publish'} */ ('publish'),
    repo,
    expectedSha: pinnedSha,
    candidateDefinitionSha: pinnedSha,
    g6DefinitionSha: pinnedSha,
    ...verified,
  }
}

const isDirectExecution =
  process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href

if (isDirectExecution) {
  const { values } = parseArgs({
    options: {
      repo: { type: 'string' },
      version: { type: 'string' },
      'expected-sha': { type: 'string' },
      'source-sha': { type: 'string' },
      'candidate-run': { type: 'string' },
      'g6-run': { type: 'string' },
      'work-dir': { type: 'string' },
      output: { type: 'string', default: '' },
      preflight: { type: 'boolean', default: false },
    },
  })
  const summary = await verifyTauriG6Candidate({
    repo: values.repo,
    version: values.version,
    expectedSha: values['expected-sha'],
    sourceSha: values['source-sha'],
    candidateRun: values['candidate-run'],
    g6Run: values['g6-run'],
    workDir: values['work-dir'],
    output: values.output,
    preflight: values.preflight,
  })
  if (summary.mode === 'preflight') {
    console.log(
      `G6 preflight OK: v${summary.version} (${summary.expectedSha.slice(0, 9)}) candidate_run=${summary.candidateRunId} g6_run=${summary.g6RunId} (${summary.expectedFileCount} verified files)`,
    )
  } else {
    console.log(
      `G6 verified ${summary.files.length} candidate files for v${summary.version} from candidate_run=${summary.candidateRunId} (g6_run=${summary.g6RunId}) without rebuilding:`,
    )
    for (const item of summary.files) {
      console.log(`  ${item.sha256}  ${item.name} (${item.bytes} bytes)`)
    }
  }
}
