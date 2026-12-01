import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import {
  APPROVED_BRANCHES,
  APPROVED_CANDIDATE_WORKFLOWS,
  APPROVED_REPOSITORY,
  REQUIRED_CHANNELS,
  REQUIRED_MAC_CHECKS,
  REQUIRED_PLATFORMS,
  REQUIRED_ROLLBACK_FAULTS,
  REQUIRED_WIN_FAULTS,
  assertCleanReleaseChannels,
  validateUnmodifiedCandidateResult,
  validateWinResultEvidence,
} from '../tools/verify-rust-release.mjs'

const APPROVED_REFS = new Set([...APPROVED_BRANCHES].map((branch) => `refs/heads/${branch}`))
const POSITIVE_INT_RE = /^[1-9]\d*$/
const SEMVER_RE = /^\d+\.\d+\.\d+$/
const SHA40_RE = /^[a-f0-9]{40}$/

function fail(message) {
  throw new Error(`g6 receipt: ${message}`)
}

function readResult(resultsDir, artifactName) {
  const file = join(resultsDir, artifactName, 'result.json')
  try {
    return JSON.parse(readFileSync(file, 'utf8'))
  } catch (error) {
    fail(`missing or unreadable ${artifactName}/result.json (${error.message})`)
  }
}

function isGreaterVersion(nextVersion, version) {
  const a = version.split('.').map(BigInt)
  const b = nextVersion.split('.').map(BigInt)
  return b.some((part, index) => part > a[index] && b.slice(0, index).every((v, i) => v === a[i]))
}

/**
 * Build a promotable G6 release receipt (`rust-migration-receipt.json`) from
 * completed dual-OS (`win32` + `darwin`), dual-channel (`latest` + `stable`),
 * unmodified candidate (`feedRewritten: false`, `resigned: false`,
 * `originalChannelYmlUsed: true`, `unmodifiedCandidate: true`), and full
 * Windows rollback fault (`kill-installer`, `block-start`, `lock-file`)
 * migration results. Throws without writing any file if any requirement fails.
 */
export function buildG6ReleaseReceipt({
  resultsDir,
  outputPath,
  artifactPrefix = 'migration-unmodified',
  repository,
  ref,
  eventName,
  from,
  oldest,
  previous,
  channels,
  candidateRunId,
  version,
  sourceSha,
  nextRunId,
  nextVersion,
  nextSourceSha,
  workflowRunId,
  definitionSha,
}) {
  if (repository !== APPROVED_REPOSITORY) {
    fail(`repository must be ${APPROVED_REPOSITORY}, got ${String(repository)}`)
  }
  if (!APPROVED_REFS.has(ref)) {
    fail(`ref must be an approved release or candidate branch, got ${String(ref)}`)
  }
  if (eventName !== 'workflow_dispatch') {
    fail(`event must be workflow_dispatch, got ${String(eventName)}`)
  }
  if (
    !resultsDir ||
    !outputPath ||
    !POSITIVE_INT_RE.test(candidateRunId || '') ||
    !SEMVER_RE.test(version || '') ||
    !SHA40_RE.test(sourceSha || '') ||
    !POSITIVE_INT_RE.test(nextRunId || '') ||
    !SEMVER_RE.test(nextVersion || '') ||
    !SHA40_RE.test(nextSourceSha || '') ||
    !POSITIVE_INT_RE.test(workflowRunId || '') ||
    !SHA40_RE.test(definitionSha || '')
  ) {
    fail('invalid or missing G6 run identity inputs')
  }
  if (sourceSha !== definitionSha || nextSourceSha !== sourceSha) {
    fail(
      `candidate sourceSha (${sourceSha}), nextSourceSha (${nextSourceSha}), and G6 definitionSha (${definitionSha}) must all match`,
    )
  }
  if (!isGreaterVersion(nextVersion, version)) {
    fail(`nextVersion (${nextVersion}) must be strictly greater than version (${version})`)
  }

  const expectedOrigins = [...new Set([oldest, previous])].sort()
  if (
    !Array.isArray(from) ||
    !expectedOrigins.every(Boolean) ||
    JSON.stringify([...from].sort()) !== JSON.stringify(expectedOrigins)
  ) {
    fail('migration requires exactly the oldest and previous Electron origins')
  }
  if (
    !Array.isArray(channels) ||
    channels.length !== REQUIRED_CHANNELS.length ||
    !REQUIRED_CHANNELS.every((ch) => channels.includes(ch))
  ) {
    fail('promotable G6 receipt requires both latest and stable channels')
  }

  const references = new Map()
  const results = []

  function bind(receipt, platform, channel, isNext) {
    const expected = isNext
      ? { runId: nextRunId, version: nextVersion, sourceSha: nextSourceSha }
      : { runId: candidateRunId, version, sourceSha }
    const arch = platform === 'win32' ? 'x64' : 'arm64'
    const artifact = platform === 'win32' ? 'rust-bundle-win' : 'rust-bundle-mac'
    if (
      !receipt ||
      receipt.mode === 'loopback' ||
      receipt.promotable === false ||
      receipt.repository !== APPROVED_REPOSITORY ||
      !APPROVED_CANDIDATE_WORKFLOWS.has(receipt.workflow) ||
      !APPROVED_BRANCHES.has(receipt.branch) ||
      receipt.platform !== platform ||
      receipt.arch !== arch ||
      receipt.channel !== channel ||
      receipt.artifact !== artifact ||
      receipt.runId !== expected.runId ||
      receipt.version !== expected.version ||
      receipt.sourceSha !== expected.sourceSha ||
      receipt.definitionSha !== expected.sourceSha ||
      !Array.isArray(receipt.channels)
    ) {
      fail(`invalid ${platform}/${channel} ${isNext ? 'next' : 'candidate'} receipt`)
    }
    assertCleanReleaseChannels(receipt.channels, `${platform}/${channel}`)
    const key = `${platform}:${isNext}`
    const identity = JSON.stringify({
      repository: receipt.repository,
      workflow: receipt.workflow,
      branch: receipt.branch,
      definitionSha: receipt.definitionSha,
      channels: receipt.channels,
    })
    if (references.has(key) && references.get(key).identity !== identity) {
      fail(`inconsistent ${key} candidate bytes or provenance across channels or origins`)
    }
    references.set(key, { identity, receipt })
  }

  if (artifactPrefix !== 'migration-unmodified') {
    fail(
      `promotable G6 receipt requires unmodified result prefix "migration-unmodified", got "${String(artifactPrefix)}"`,
    )
  }

  for (const origin of expectedOrigins) {
    for (const channel of REQUIRED_CHANNELS) {
      const mac = readResult(resultsDir, `${artifactPrefix}-mac-${origin}-${channel}`)
      if (
        mac.from !== origin ||
        mac.to !== version ||
        mac.next !== nextVersion ||
        mac.passed !== true ||
        mac.skipped ||
        mac.failure ||
        mac.blocked ||
        !Array.isArray(mac.checks) ||
        !REQUIRED_MAC_CHECKS.every((step) => mac.checks.includes(step))
      ) {
        fail(`incomplete or failed mac migration ${origin}/${channel}`)
      }
      validateUnmodifiedCandidateResult(mac, `${origin}/${channel}/darwin`, {
        platform: 'darwin',
        channel,
        version,
        nextVersion,
        requireNext: true,
      })
      bind(mac.toReceipt, 'darwin', channel, false)
      bind(mac.nextReceipt, 'darwin', channel, true)
      results.push({ platform: 'darwin', channel, status: 'PASS', result: mac })

      for (const fault of REQUIRED_WIN_FAULTS) {
        const win = readResult(
          resultsDir,
          `${artifactPrefix}-windows-${origin}-${channel}-${fault}`,
        )
        if (
          win.from !== origin ||
          win.to !== version ||
          win.next !== nextVersion ||
          win.fault !== fault ||
          win.passed !== true ||
          win.skipped ||
          win.failure ||
          win.blocked
        ) {
          fail(`failed or skipped Windows migration ${origin}/${channel}/${fault}`)
        }
        validateUnmodifiedCandidateResult(win, `${origin}/${channel}/win32/${fault}`, {
          platform: 'win32',
          channel,
          version,
          nextVersion,
          requireNext: fault === 'none',
        })
        validateWinResultEvidence(win, {
          origin,
          channel,
          version,
          nextVersion,
          fault,
          context: `${origin}/${channel}/${fault}`,
        })
        bind(win.toReceipt, 'win32', channel, false)
        bind(win.nextReceipt, 'win32', channel, true)
        results.push({ platform: 'win32', channel, fault, status: 'PASS', result: win })
      }
    }
  }

  const win = references.get('win32:false')?.receipt
  const mac = references.get('darwin:false')?.receipt
  const nextWin = references.get('win32:true')?.receipt
  const nextMac = references.get('darwin:true')?.receipt
  if (!win || !mac || !nextWin || !nextMac) {
    fail('missing platform receipts for candidate or next build')
  }
  if (
    win.definitionSha !== mac.definitionSha ||
    win.workflow !== mac.workflow ||
    win.branch !== mac.branch ||
    nextWin.definitionSha !== nextMac.definitionSha ||
    nextWin.workflow !== nextMac.workflow ||
    nextWin.branch !== nextMac.branch
  ) {
    fail('candidate workflow definitions or provenance differ across platforms')
  }

  const receipt = {
    schema: 'seuoffice-rust-migration/v2',
    g6: 'PASS',
    status: 'PASS',
    promotable: true,
    channels: [...REQUIRED_CHANNELS],
    platformsVerified: [...REQUIRED_PLATFORMS],
    rollbackFaults: [...REQUIRED_ROLLBACK_FAULTS],
    sourceSha,
    definitionSha,
    workflowRunId,
    candidateRunId,
    version,
    next: {
      runId: nextRunId,
      version: nextVersion,
      sourceSha: nextSourceSha,
      definitionSha: nextWin.definitionSha,
      repository: nextWin.repository,
      workflow: nextWin.workflow,
      branch: nextWin.branch,
      platforms: [nextWin, nextMac].map(({ platform, arch, artifact, channels: nextChannels }) => ({
        platform,
        arch,
        artifact,
        channels: nextChannels,
      })),
    },
    origins: expectedOrigins,
    results,
    platforms: [win, mac].map(({ platform, arch, channels: targetChannels }) => ({
      platform,
      arch,
      channels: targetChannels,
    })),
  }

  mkdirSync(dirname(outputPath), { recursive: true })
  writeFileSync(outputPath, `${JSON.stringify(receipt, null, 2)}\n`)
  return receipt
}

const isDirectExecution =
  process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href

if (isDirectExecution) {
  const env = process.env
  const receipt = buildG6ReleaseReceipt({
    resultsDir: env.RESULTS,
    outputPath: env.OUTPUT_PATH,
    artifactPrefix: env.ARTIFACT_PREFIX || 'migration-unmodified',
    repository: env.GITHUB_REPOSITORY,
    ref: env.GITHUB_REF,
    eventName: env.GITHUB_EVENT_NAME,
    from: JSON.parse(env.FROM || '[]'),
    oldest: env.OLDEST,
    previous: env.PREVIOUS,
    channels: JSON.parse(env.CHANNELS || '[]'),
    candidateRunId: env.CANDIDATE_RUN,
    version: env.VERSION,
    sourceSha: env.SOURCE_SHA,
    nextRunId: env.NEXT_RUN,
    nextVersion: env.NEXT_VERSION,
    nextSourceSha: env.NEXT_SOURCE_SHA,
    workflowRunId: env.GITHUB_RUN_ID,
    definitionSha: env.GITHUB_SHA,
  })
  console.log(
    `Issued promotable G6 receipt (${receipt.schema}): v${receipt.version} candidate_run=${receipt.candidateRunId} g6_run=${receipt.workflowRunId} channels=${receipt.channels.join(',')} results=${receipt.results.length}`,
  )
}
