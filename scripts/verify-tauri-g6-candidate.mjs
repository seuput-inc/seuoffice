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

/**
 * Verify a G6-tested Tauri candidate run and (unless preflight=true) download
 * its exact 14 release files into `output` after recomputing every SHA-256 and
 * feed SHA-512 digest against the G6 receipt and bundle manifests.
 */
export async function verifyTauriG6Candidate({
  repo,
  version,
  sourceSha,
  candidateRun,
  g6Run,
  workDir,
  output = '',
  preflight = false,
  execGh = defaultExecGh,
}) {
  if (repo !== ALLOWED_REPOSITORY) {
    throw new Error(`release repository must be ${ALLOWED_REPOSITORY}, got "${repo || ''}"`)
  }
  if (
    !SEMVER_RE.test(version || '') ||
    !SHA40_RE.test(sourceSha || '') ||
    !POSITIVE_INT_RE.test(candidateRun || '') ||
    !POSITIVE_INT_RE.test(g6Run || '') ||
    candidateRun === g6Run ||
    !workDir ||
    (!preflight && !output)
  ) {
    throw new Error(
      'invalid arguments: expected repo, x.y.z version, 40-hex sourceSha, distinct positive candidateRun and g6Run, workDir, and output (unless preflight)',
    )
  }

  // 1. Validate the G6 migration workflow run and its artifacts.
  const g6Meta = parseRun(execGh(['api', `repos/${repo}/actions/runs/${g6Run}`]), `g6_run ${g6Run}`)
  if (
    String(g6Meta.id) !== g6Run ||
    g6Meta.repository?.full_name !== repo ||
    g6Meta.head_repository?.full_name !== repo ||
    g6Meta.path !== G6_WORKFLOW_PATH ||
    g6Meta.event !== 'workflow_dispatch' ||
    g6Meta.status !== 'completed' ||
    g6Meta.conclusion !== 'success' ||
    !SHA40_RE.test(g6Meta.head_sha || '')
  ) {
    throw new Error(
      `g6_run ${g6Run} is not a completed successful ${G6_WORKFLOW_PATH} dispatch on ${repo}`,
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

  // 2. Validate the candidate bundle producer run and its artifacts.
  const candidateMeta = parseRun(
    execGh(['api', `repos/${repo}/actions/runs/${candidateRun}`]),
    `candidate_run ${candidateRun}`,
  )
  if (
    String(candidateMeta.id) !== candidateRun ||
    candidateMeta.repository?.full_name !== repo ||
    candidateMeta.head_repository?.full_name !== repo ||
    !ALLOWED_CANDIDATE_WORKFLOWS.has(candidateMeta.path) ||
    candidateMeta.event !== 'workflow_dispatch' ||
    candidateMeta.status !== 'completed' ||
    candidateMeta.conclusion !== 'success' ||
    !SHA40_RE.test(candidateMeta.head_sha || '')
  ) {
    throw new Error(
      `candidate_run ${candidateRun} is not a completed successful Tauri candidate dispatch on ${repo}`,
    )
  }

  const candidateArtifacts = flattenArtifacts(
    execGh([
      'api',
      '--paginate',
      '--slurp',
      `repos/${repo}/actions/runs/${candidateRun}/artifacts?per_page=100`,
    ]),
    `candidate_run ${candidateRun}`,
  )
  assertNoForbiddenArtifacts(candidateArtifacts, `candidate_run ${candidateRun}`)
  requireSingleLiveArtifact(candidateArtifacts, 'rust-bundle-win', `candidate_run ${candidateRun}`)
  requireSingleLiveArtifact(candidateArtifacts, 'rust-bundle-mac', `candidate_run ${candidateRun}`)

  // 3. Download the G6 receipt into a clean working directory and validate it.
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
    sourceSha,
    candidateDefinitionSha: candidateMeta.head_sha,
    g6DefinitionSha: g6Meta.head_sha,
    candidateRunId: candidateRun,
    g6RunId: g6Run,
  })

  if (preflight) {
    return {
      mode: /** @type {'preflight'} */ ('preflight'),
      repo,
      version,
      sourceSha,
      candidateRunId: candidateRun,
      candidateDefinitionSha: candidateMeta.head_sha,
      g6RunId: g6Run,
      g6DefinitionSha: g6Meta.head_sha,
      expectedFileCount: receiptCheck.expectedFiles.size,
    }
  }

  // 4. Download both candidate bundles from candidate_run (never rebuilt) and
  // verify every byte's SHA-256 and feed SHA-512 before copying to output.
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
    sourceSha,
    candidateDefinitionSha: candidateMeta.head_sha,
    g6DefinitionSha: g6Meta.head_sha,
    candidateRunId: candidateRun,
    receiptDir,
    g6RunId: g6Run,
  })

  return {
    mode: /** @type {'publish'} */ ('publish'),
    repo,
    candidateDefinitionSha: candidateMeta.head_sha,
    g6DefinitionSha: g6Meta.head_sha,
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
    sourceSha: values['source-sha'],
    candidateRun: values['candidate-run'],
    g6Run: values['g6-run'],
    workDir: values['work-dir'],
    output: values.output,
    preflight: values.preflight,
  })
  if (summary.mode === 'preflight') {
    console.log(
      `G6 preflight OK: v${summary.version} (${summary.sourceSha.slice(0, 9)}) candidate_run=${summary.candidateRunId} g6_run=${summary.g6RunId} (${summary.expectedFileCount} verified files)`,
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
