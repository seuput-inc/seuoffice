import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { copyFile, lstat, mkdir, readFile, readdir } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const FORBIDDEN_RELEASE_MARKERS = [
  '-qa-loopback',
  '-migration-seam',
  '127.0.0.1',
  'seuoffice-tauri-releases',
]

export const APPROVED_REPOSITORY = 'seuput-inc/seuoffice'
export const APPROVED_CANDIDATE_WORKFLOWS = new Set([
  '.github/workflows/seuoffice-shell.yml',
  '.github/workflows/seuoffice-desktop.yml',
])
export const APPROVED_BRANCHES = new Set(['main', 'integration/tauri-first-candidate'])
export const REQUIRED_CHANNELS = ['latest', 'stable']
export const REQUIRED_PLATFORMS = ['win32', 'darwin']
export const REQUIRED_ROLLBACK_FAULTS = ['kill-installer', 'block-start', 'lock-file']
export const REQUIRED_WIN_FAULTS = ['none', ...REQUIRED_ROLLBACK_FAULTS]
export const REQUIRED_MAC_CHECKS = [
  'profile-initially-absent',
  'seeded',
  'candidate-ui-data',
  'second-update-ui-data',
  'clean-document-update',
  'unsaved-document-prompt',
  'unsaved-text-kept',
]

const SHA256_RE = /^[a-f0-9]{64}$/
const SHA40_RE = /^[a-f0-9]{40}$/
const SEMVER_RE = /^\d+\.\d+\.\d+$/
const ORIGIN_TAG_RE = /^v(\d+\.\d+\.\d+)$/
const POSITIVE_INT_RE = /^[1-9]\d*$/

function stripYamlScalar(raw) {
  const trimmed = raw.trim()
  if (
    trimmed.length >= 2 &&
    ((trimmed.startsWith("'") && trimmed.endsWith("'")) ||
      (trimmed.startsWith('"') && trimmed.endsWith('"')))
  ) {
    return trimmed.slice(1, -1)
  }
  return trimmed
}

/**
 * Parse electron-updater feed YAML (latest*.yml / stable*.yml) without external
 * dependencies so release verification runs without npm install.
 */
export function parseReleaseFeedYaml(text, feedName) {
  for (const marker of FORBIDDEN_RELEASE_MARKERS) {
    if (text.includes(marker)) {
      throw new Error(`forbidden marker "${marker}" found in ${feedName}`)
    }
  }
  const result = { version: '', path: '', sha512: '', files: [] }
  let inFiles = false
  let current = null
  for (const rawLine of text.replace(/\r\n/g, '\n').split('\n')) {
    if (!rawLine.trim() || rawLine.trim().startsWith('#')) continue
    if (/^files:\s*$/.test(rawLine)) {
      inFiles = true
      current = null
      continue
    }
    if (inFiles && /^ {2}- /.test(rawLine)) {
      current = {}
      result.files.push(current)
      const rest = rawLine.slice(4)
      const sep = rest.indexOf(':')
      if (sep === -1) throw new Error(`malformed list item in ${feedName}`)
      const key = rest.slice(0, sep).trim()
      const value = stripYamlScalar(rest.slice(sep + 1))
      current[key] = key === 'size' || key === 'blockMapSize' ? Number(value) : value
      continue
    }
    if (inFiles && /^ {4}\S/.test(rawLine)) {
      if (!current) throw new Error(`orphaned file property in ${feedName}`)
      const trimmed = rawLine.trim()
      const sep = trimmed.indexOf(':')
      if (sep === -1) throw new Error(`malformed file property in ${feedName}`)
      const key = trimmed.slice(0, sep).trim()
      const value = stripYamlScalar(trimmed.slice(sep + 1))
      current[key] = key === 'size' || key === 'blockMapSize' ? Number(value) : value
      continue
    }
    inFiles = false
    current = null
    const sep = rawLine.indexOf(':')
    if (sep === -1) throw new Error(`malformed top-level line in ${feedName}`)
    const key = rawLine.slice(0, sep).trim()
    const value = stripYamlScalar(rawLine.slice(sep + 1))
    if (key === 'version' || key === 'path' || key === 'sha512') {
      result[key] = value
    }
  }
  return result
}

async function digestFile(file, algorithm, encoding) {
  const hash = createHash(algorithm)
  for await (const chunk of createReadStream(file)) hash.update(chunk)
  return hash.digest(encoding)
}

function parseVersion(value) {
  if (typeof value !== 'string' || !SEMVER_RE.test(value)) {
    throw new Error(`invalid version: ${String(value)}`)
  }
  return value.split('.').map(BigInt)
}

function isGreaterVersion(candidate, baseline) {
  return candidate.some(
    (part, index) =>
      part > baseline[index] && candidate.slice(0, index).every((v, i) => v === baseline[i]),
  )
}

function hasExactSet(actual, expected) {
  if (!Array.isArray(actual) || actual.length !== expected.length) return false
  const actualSet = new Set(actual)
  return actualSet.size === expected.length && expected.every((item) => actualSet.has(item))
}

function expectedChannelEntries(platform, version, channelName) {
  const suffix = channelName === 'stable' ? '-stable' : ''
  const entries =
    platform === 'win32'
      ? [[`SeuOffice-Setup-${version}${suffix}.exe`, 'installer']]
      : [
          [`SeuOffice-${version}-arm64${suffix}.dmg`, 'installer'],
          [`SeuOffice-${version}-arm64-mac${suffix}.zip`, 'archive'],
        ]
  entries.push([`${entries.at(-1)[0]}.blockmap`, 'blockmap'])
  entries.push([`${channelName}${platform === 'darwin' ? '-mac' : ''}.yml`, 'feed'])
  return entries
}

function assertCleanFilename(name) {
  for (const marker of FORBIDDEN_RELEASE_MARKERS) {
    if (name.includes(marker)) {
      throw new Error(`forbidden release filename: ${name}`)
    }
  }
}

export function assertCleanReleaseChannels(channels, context) {
  if (!Array.isArray(channels) || channels.length !== REQUIRED_CHANNELS.length) {
    throw new Error(`invalid release channels in ${context}`)
  }
  for (const channel of channels) {
    if (!channel || !Array.isArray(channel.files)) {
      throw new Error(`invalid channel files in ${context}`)
    }
    for (const file of channel.files) {
      if (typeof file?.name !== 'string' || typeof file?.relativePath !== 'string') {
        throw new Error(`invalid file entry in ${context}`)
      }
      assertCleanFilename(file.name)
      assertCleanFilename(file.relativePath)
    }
  }
}

function findReceiptFeedEntry(receipt, channelName, platform) {
  const expectedName = `${channelName}${platform === 'darwin' ? '-mac' : ''}.yml`
  const ch = receipt?.channels?.find((item) => item?.channel === channelName)
  return ch?.files?.find((file) => file?.kind === 'feed' && file?.name === expectedName) ?? null
}

function assertServedChannelYml(evidence, receipt, { platform, channel, version, slot, context }) {
  const feedEntry = findReceiptFeedEntry(receipt, channel, platform)
  const expectedUrl = feedEntry
    ? `https://github.com/${APPROVED_REPOSITORY}/releases/download/v${version}/${feedEntry.name}`
    : ''
  if (
    !feedEntry ||
    !evidence ||
    evidence.verified !== true ||
    evidence.file !== feedEntry.name ||
    evidence.bytes !== feedEntry.bytes ||
    evidence.sha256 !== feedEntry.sha256 ||
    evidence.url !== expectedUrl
  ) {
    throw new Error(
      `missing or mismatched HTTP-served original channel YML evidence (${slot}) in ${context} (got url=${String(evidence?.url)}, sha256=${String(evidence?.sha256)}, verified=${String(evidence?.verified)})`,
    )
  }
}

/**
 * Require explicit proof that a migration result ran against unmodified
 * candidate bytes using original channel YML feeds without localhost feed
 * rewriting or macOS bundle re-signing, backed by HTTP-served channel YML
 * digest evidence matching the candidate receipt.
 */
export function validateUnmodifiedCandidateResult(result, context, options = {}) {
  if (
    !result ||
    result.feedRewritten !== false ||
    result.resigned !== false ||
    result.originalChannelYmlUsed !== true ||
    result.unmodifiedCandidate !== true
  ) {
    throw new Error(
      `non-promotable modified/rewritten/resigned migration result in ${context} (feedRewritten=${String(result?.feedRewritten)}, resigned=${String(result?.resigned)}, originalChannelYmlUsed=${String(result?.originalChannelYmlUsed)}, unmodifiedCandidate=${String(result?.unmodifiedCandidate)})`,
    )
  }
  const { platform, channel, version, nextVersion, requireNext = false } = options
  if (platform && channel && version) {
    const evidence = result.channelYmlEvidence
    assertServedChannelYml(evidence?.to, result.toReceipt, {
      platform,
      channel,
      version,
      slot: 'to',
      context,
    })
    if (requireNext) {
      assertServedChannelYml(evidence?.next, result.nextReceipt, {
        platform,
        channel,
        version: nextVersion,
        slot: 'next',
        context,
      })
    }
  }
}

function findStep(steps, name) {
  return steps.find((step) => step?.step === name)
}

function stepIndexes(steps, name) {
  return steps.flatMap((step, index) => (step?.step === name ? [index] : []))
}

// An absolute Windows path, lower-cased with backslashes and no trailing
// separator, or '' when the value is not one.
function normalizeWinPath(value) {
  const raw = typeof value === 'string' ? value.trim().replace(/\//g, '\\') : ''
  return /^[a-z]:\\/i.test(raw) ? raw.replace(/\\+$/, '').toLowerCase() : ''
}

function escapeRegExp(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

/**
 * Verify measured Windows migration and rollback fault evidence inside a
 * `win-desktop.ps1` result object. Fails closed on missing step payloads,
 * cleanup errors, an installer other than the channel's candidate installer,
 * unverified rollback versions/Uninstall keys, unregistered RunOnce, a
 * block-start without the execution deny on the staged candidate exe of the
 * install folder (or with retired IFEO evidence), wrong block-start exit code
 * or failed auto-restart, a lock-file run someone answered or that did not say
 * the installed version stays, or missing real HTTP server `.blockmap` request
 * proof.
 */
export function validateWinResultEvidence(
  result,
  { origin, channel, version, nextVersion, fault, context },
) {
  const originMatch = ORIGIN_TAG_RE.exec(origin || '')
  if (!originMatch) {
    throw new Error(`invalid origin tag "${String(origin)}" in ${context}`)
  }
  const originVersion = originMatch[1]
  if (!Array.isArray(result.steps)) {
    throw new Error(`missing Windows steps ${context}`)
  }
  const steps = result.steps
  if (
    result.cleanupErrors !== undefined &&
    !(Array.isArray(result.cleanupErrors) && result.cleanupErrors.length === 0)
  ) {
    throw new Error(`Windows run reported cleanup errors in ${context}`)
  }
  if (!REQUIRED_CHANNELS.includes(channel) || result.channel !== channel) {
    throw new Error(
      `Windows result channel ${String(result.channel)} does not match ${String(channel)} in ${context}`,
    )
  }

  const profileStep = findStep(steps, 'profile')
  if (profileStep?.data?.initiallyAbsent !== true) {
    throw new Error(`missing clean profile evidence ${context}`)
  }
  const installedStep = findStep(steps, 'installed')
  if (installedStep?.data?.exit !== 0 || installedStep?.data?.version !== originVersion) {
    throw new Error(`invalid origin install evidence ${context}`)
  }
  if (!findStep(steps, 'seeded') || !findStep(steps, 'installer-started')) {
    throw new Error(`missing seed or installer-started step ${context}`)
  }
  const installerPath = normalizeWinPath(findStep(steps, 'installer-started')?.data?.path)
  const installerName = `seuoffice-setup-${version}${channel === 'stable' ? '-stable' : ''}.exe`
  if (
    stepIndexes(steps, 'installer-started').length !== 1 ||
    !new RegExp(`-updater\\\\pending\\\\${escapeRegExp(installerName)}$`).test(installerPath)
  ) {
    throw new Error(
      `installer-started is not the ${channel} candidate update installer ${installerName} in ${context} (path=${String(findStep(steps, 'installer-started')?.data?.path)})`,
    )
  }
  const installedDir = normalizeWinPath(installedStep.data.dir)

  const expectedAfterVersion = fault === 'none' ? version : originVersion
  const afterInstall = findStep(steps, 'after-install')
  const checked = findStep(steps, 'checked')
  if (afterInstall?.data?.version !== expectedAfterVersion) {
    throw new Error(`unexpected after-install version in ${context}`)
  }
  if (checked?.data?.version !== expectedAfterVersion) {
    throw new Error(`unexpected checked version in ${context}`)
  }

  if (fault === 'none') {
    const ended = findStep(steps, 'installer-ended')
    if (ended?.data?.exit !== 0) {
      throw new Error(`non-zero installer exit in ${context}`)
    }
    const dl = findStep(steps, 'second-update-download')?.data
    if (
      !dl ||
      dl.blockMap !== true ||
      !Number.isSafeInteger(dl.blockMapRequests) ||
      !(dl.blockMapRequests > 0) ||
      dl.wholeFile !== false ||
      !Number.isSafeInteger(dl.rangeRequests) ||
      !(dl.rangeRequests > 0) ||
      !Number.isSafeInteger(dl.rangeBytes) ||
      !(dl.rangeBytes > 0) ||
      !Number.isSafeInteger(dl.installerBytes) ||
      !(dl.installerBytes > 0) ||
      !(dl.rangeBytes < dl.installerBytes)
    ) {
      throw new Error(
        `missing server-verified differential blockmap download evidence in ${context}`,
      )
    }
    const secondUpdate = findStep(steps, 'second-update')
    if (secondUpdate?.data?.version !== nextVersion) {
      throw new Error(`missing second-update version evidence in ${context}`)
    }
    return
  }

  if (fault === 'kill-installer') {
    if (!findStep(steps, 'installer-killed')) {
      throw new Error(`missing installer-killed rollback evidence in ${context}`)
    }
    const recovery = findStep(steps, 'sign-in-recovery')?.data
    if (
      !recovery ||
      recovery.runOnceRegistered !== true ||
      recovery.runOnceExitCode !== 0 ||
      recovery.scriptLeft !== false ||
      recovery.previousLeft !== false ||
      recovery.previousAppRestored !== true ||
      recovery.uninstallKeyRestored !== true
    ) {
      throw new Error(`incomplete or unverified kill-installer RunOnce rollback in ${context}`)
    }
    return
  }

  if (fault === 'block-start') {
    // win-desktop.ps1 denies running the staged candidate SeuOffice.exe in
    // the install folder while the installer runs, so its launch fails and
    // hooks.nsh must roll back. The retired IFEO debugger never stopped that
    // launch (run 46551440580), so its evidence proves nothing.
    if (findStep(steps, 'ifeo-blocked')) {
      throw new Error(`retired IFEO block-start evidence is not accepted in ${context}`)
    }
    const blockedIndexes = stepIndexes(steps, 'start-blocked')
    const blockedIndex = blockedIndexes.length === 1 ? blockedIndexes[0] : -1
    const blocked = steps[blockedIndex]?.data
    const startedIndex = steps.findIndex((step) => step?.step === 'installer-started')
    const endedIndexes = stepIndexes(steps, 'installer-ended')
    const endedIndex = endedIndexes.length === 1 ? endedIndexes[0] : -1
    const afterIndex = steps.indexOf(afterInstall)
    const expectedExe = installedDir ? `${installedDir}\\seuoffice.exe` : ''
    if (
      !blocked ||
      !expectedExe ||
      normalizeWinPath(blocked.path) !== expectedExe ||
      blocked.version !== version ||
      typeof blocked.seconds !== 'number' ||
      !Number.isFinite(blocked.seconds) ||
      blocked.seconds < 0 ||
      !(startedIndex < blockedIndex && blockedIndex < endedIndex && endedIndex < afterIndex) ||
      normalizeWinPath(afterInstall?.data?.installDir) !== installedDir
    ) {
      throw new Error(
        `missing or mismatched staged candidate exe execution-deny block-start evidence in ${context} (installedDir=${String(installedStep?.data?.dir)}, path=${String(blocked?.path)}, version=${String(blocked?.version)}, afterInstallDir=${String(afterInstall?.data?.installDir)})`,
      )
    }
    const ended = steps[endedIndex]
    if (ended?.data?.exit !== 3) {
      throw new Error(
        `block-start rollback requires installer exit code 3 in ${context}, got ${String(ended?.data?.exit)}`,
      )
    }
    if (
      afterInstall?.data?.autoRestarted !== true ||
      afterInstall?.data?.appStartedByInstaller !== true ||
      afterInstall?.data?.previousAppRestored !== true ||
      afterInstall?.data?.uninstallKeyRestored !== true
    ) {
      throw new Error(`incomplete block-start rollback or auto-restart evidence in ${context}`)
    }
    return
  }

  if (fault === 'lock-file') {
    const held = findStep(steps, 'file-held')
    if (!installedDir || !normalizeWinPath(held?.data?.path).startsWith(`${installedDir}\\`)) {
      throw new Error(
        `missing file-held evidence inside the install folder in ${context} (path=${String(held?.data?.path)})`,
      )
    }
    // hooks.nsh asks no one in an update: the installer must end with exit 5
    // on its own and say on its progress page that the installed version
    // stays, with nothing answered.
    const ended = findStep(steps, 'installer-ended')
    const noticed = ended?.data?.noticed
    const answered = ended?.data?.answered
    if (
      ended?.data?.exit !== 5 ||
      !Array.isArray(noticed) ||
      noticed.length === 0 ||
      !noticed.every(
        (text) => typeof text === 'string' && text.includes('The installed version stays.'),
      ) ||
      (answered !== undefined && !(Array.isArray(answered) && answered.length === 0))
    ) {
      throw new Error(
        `missing lock-file exit 5 / unanswered installed-version-stays notice evidence in ${context}`,
      )
    }
    if (
      afterInstall?.data?.appStartedByInstaller !== true ||
      afterInstall?.data?.uninstallKeyRestored !== true
    ) {
      throw new Error(
        `lock-file did not restart previous app or preserve Uninstall key in ${context}`,
      )
    }
    return
  }

  throw new Error(`unknown Windows fault "${String(fault)}" in ${context}`)
}

/**
 * Validate a promotable G6 migration receipt directory against expected
 * candidate and G6 run identities. Fails closed on missing, baseline-only,
 * loopback, non-promotable, non-PASS, single-channel, missing-rollback, or
 * mismatched receipts.
 */
export async function validateMigrationReceipt({
  receiptDir,
  version,
  sourceSha,
  candidateDefinitionSha,
  g6DefinitionSha = candidateDefinitionSha,
  candidateRunId,
  g6RunId,
}) {
  if (
    !receiptDir ||
    !POSITIVE_INT_RE.test(g6RunId || '') ||
    !SEMVER_RE.test(version || '') ||
    !SHA40_RE.test(sourceSha || '') ||
    !SHA40_RE.test(candidateDefinitionSha || '') ||
    !SHA40_RE.test(g6DefinitionSha || '') ||
    !POSITIVE_INT_RE.test(candidateRunId || '')
  ) {
    throw new Error('invalid release verifier arguments')
  }

  const receiptNames = await readdir(receiptDir)
  if (receiptNames.length !== 1 || receiptNames[0] !== 'rust-migration-receipt.json') {
    throw new Error('invalid migration receipt artifact')
  }
  const receiptPath = join(receiptDir, receiptNames[0])
  if (!(await lstat(receiptPath)).isFile()) {
    throw new Error('migration receipt must be a regular file')
  }
  const receipt = JSON.parse(await readFile(receiptPath, 'utf8'))
  if (
    receipt.promotable !== true ||
    receipt.mode === 'loopback' ||
    receipt.g6 !== 'PASS' ||
    receipt.status !== 'PASS'
  ) {
    throw new Error(
      `migration receipt is not promotable or did not explicitly PASS (g6=${String(receipt.g6)}, status=${String(receipt.status)}, promotable=${String(receipt.promotable)})`,
    )
  }
  if (
    receipt.schema !== 'seuoffice-rust-migration/v2' ||
    receipt.sourceSha !== sourceSha ||
    receipt.definitionSha !== g6DefinitionSha ||
    receipt.workflowRunId !== g6RunId ||
    receipt.candidateRunId !== candidateRunId ||
    receipt.version !== version ||
    !hasExactSet(receipt.channels, REQUIRED_CHANNELS) ||
    !hasExactSet(receipt.platformsVerified, REQUIRED_PLATFORMS) ||
    !hasExactSet(receipt.rollbackFaults, REQUIRED_ROLLBACK_FAULTS) ||
    !Array.isArray(receipt.platforms) ||
    receipt.platforms.length !== 2
  ) {
    throw new Error('invalid migration receipt identity or coverage')
  }

  const next = receipt.next
  const currentParts = parseVersion(version)
  const nextParts = parseVersion(next?.version)
  if (
    !isGreaterVersion(nextParts, currentParts) ||
    !POSITIVE_INT_RE.test(next.runId || '') ||
    next.repository !== APPROVED_REPOSITORY ||
    !APPROVED_CANDIDATE_WORKFLOWS.has(next.workflow) ||
    !APPROVED_BRANCHES.has(next.branch) ||
    next.sourceSha !== sourceSha ||
    next.definitionSha !== candidateDefinitionSha ||
    !Array.isArray(next.platforms) ||
    next.platforms.length !== 2
  ) {
    throw new Error('invalid next candidate identity or provenance')
  }

  const expectedResultCount =
    receipt.origins?.length * REQUIRED_CHANNELS.length * (1 + REQUIRED_WIN_FAULTS.length)
  if (
    !Array.isArray(receipt.origins) ||
    receipt.origins.length < 1 ||
    receipt.origins.some((origin) => typeof origin !== 'string' || !ORIGIN_TAG_RE.test(origin)) ||
    new Set(receipt.origins).size !== receipt.origins.length ||
    !Array.isArray(receipt.results) ||
    receipt.results.length !== expectedResultCount
  ) {
    throw new Error('invalid migration result set')
  }

  for (const origin of receipt.origins) {
    for (const channel of REQUIRED_CHANNELS) {
      for (const [platform, fault] of [
        ['darwin', null],
        ...REQUIRED_WIN_FAULTS.map((f) => ['win32', f]),
      ]) {
        const matches = receipt.results.filter(
          (item) =>
            item?.platform === platform &&
            item?.channel === channel &&
            item.result?.from === origin &&
            (platform === 'darwin' || item.result.fault === fault),
        )
        if (matches.length !== 1) {
          throw new Error(`missing migration result ${origin}/${channel}/${platform}/${fault}`)
        }
        const entry = matches[0]
        if (entry.status !== 'PASS') {
          throw new Error(
            `migration result ${origin}/${channel}/${platform}/${fault} did not PASS (status=${String(entry.status)})`,
          )
        }
        const result = entry.result
        const actualNext = next.platforms.find((item) => item?.platform === platform)
        const actualCandidate = receipt.platforms.find((item) => item?.platform === platform)
        const arch = platform === 'win32' ? 'x64' : 'arm64'
        const artifact = platform === 'win32' ? 'rust-bundle-win' : 'rust-bundle-mac'
        for (const [item, identity, stored, expectedWorkflow, expectedBranch] of [
          [
            result.toReceipt,
            { runId: candidateRunId, version, sourceSha, definitionSha: candidateDefinitionSha },
            actualCandidate,
            null,
            null,
          ],
          [result.nextReceipt, next, actualNext, next.workflow, next.branch],
        ]) {
          if (
            !item ||
            !stored ||
            item.mode === 'loopback' ||
            item.promotable === false ||
            item.repository !== APPROVED_REPOSITORY ||
            !APPROVED_CANDIDATE_WORKFLOWS.has(item.workflow) ||
            !APPROVED_BRANCHES.has(item.branch) ||
            (expectedWorkflow && item.workflow !== expectedWorkflow) ||
            (expectedBranch && item.branch !== expectedBranch) ||
            item.platform !== platform ||
            item.arch !== arch ||
            item.artifact !== artifact ||
            item.channel !== channel ||
            ['runId', 'version', 'sourceSha', 'definitionSha'].some(
              (key) => item[key] !== identity[key],
            ) ||
            JSON.stringify(item.channels) !== JSON.stringify(stored.channels)
          ) {
            throw new Error(`inconsistent ${platform}/${channel} migration evidence`)
          }
        }
        if (
          result.to !== version ||
          result.next !== next.version ||
          result.passed !== true ||
          result.skipped ||
          result.failure ||
          result.blocked
        ) {
          throw new Error(`failed migration ${origin}/${channel}/${platform}/${fault}`)
        }
        validateUnmodifiedCandidateResult(result, `${origin}/${channel}/${platform}/${fault}`, {
          platform,
          channel,
          version,
          nextVersion: next.version,
          requireNext: platform === 'darwin' || fault === 'none',
        })
        if (platform === 'darwin') {
          if (
            !Array.isArray(result.checks) ||
            !REQUIRED_MAC_CHECKS.every((step) => result.checks.includes(step))
          ) {
            throw new Error(`incomplete mac migration ${origin}/${channel}`)
          }
        } else {
          validateWinResultEvidence(result, {
            origin,
            channel,
            version,
            nextVersion: next.version,
            fault,
            context: `${origin}/${channel}/${fault}`,
          })
        }
      }
    }
  }

  // Validate both platforms' channel file inventories in the receipt itself.
  const expectedFiles = new Map()
  for (const [platform, arch, signing] of [
    ['win32', 'x64', 'unsigned'],
    ['darwin', 'arm64', 'ad-hoc'],
  ]) {
    const matchingPlatforms = receipt.platforms.filter(
      (item) => item?.platform === platform && item.arch === arch,
    )
    if (
      matchingPlatforms.length !== 1 ||
      !Array.isArray(matchingPlatforms[0].channels) ||
      matchingPlatforms[0].channels.length !== 2 ||
      !REQUIRED_CHANNELS.every(
        (name) =>
          matchingPlatforms[0].channels.filter((item) => item?.channel === name).length === 1,
      )
    ) {
      throw new Error(`invalid ${platform} migration receipt`)
    }
    for (const channel of matchingPlatforms[0].channels) {
      const expected = expectedChannelEntries(platform, version, channel.channel)
      if (
        channel.signing !== signing ||
        !Array.isArray(channel.files) ||
        channel.files.length !== expected.length
      ) {
        throw new Error(`invalid ${platform} ${channel.channel} migration receipt`)
      }
      for (const [name, kind] of expected) {
        assertCleanFilename(name)
        const matches = channel.files.filter((entry) => entry?.name === name)
        if (matches.length !== 1) throw new Error(`missing or ambiguous receipt entry ${name}`)
        const entry = matches[0]
        if (
          entry.kind !== kind ||
          entry.relativePath !== `${version}/${name}` ||
          !SHA256_RE.test(entry.sha256 || '') ||
          !Number.isSafeInteger(entry.bytes) ||
          entry.bytes <= 0 ||
          expectedFiles.has(name)
        ) {
          throw new Error(`invalid receipt entry ${name}`)
        }
        expectedFiles.set(name, entry)
      }
    }
  }
  if (expectedFiles.size !== 14) {
    throw new Error(`expected 14 desktop release files in receipt, got ${expectedFiles.size}`)
  }

  return { receipt, next, expectedFiles }
}

/**
 * Verify both candidate artifacts against the G6 receipt and actual downloaded
 * file bytes (SHA-256, byte size, feed YAML SHA-512), then copy the exact 14
 * verified files into `output` without rebuilding or altering any bytes.
 */
export async function verifyRustRelease({
  root,
  output,
  version,
  sourceSha,
  candidateDefinitionSha,
  g6DefinitionSha = candidateDefinitionSha,
  candidateRunId,
  receiptDir,
  g6RunId,
}) {
  if (!root || !output) {
    throw new Error('invalid release verifier arguments')
  }
  const { receipt, next } = await validateMigrationReceipt({
    receiptDir,
    version,
    sourceSha,
    candidateDefinitionSha,
    g6DefinitionSha,
    candidateRunId,
    g6RunId,
  })

  const files = []
  for (const [artifact, platform, arch, signing] of [
    ['rust-bundle-win', 'win32', 'x64', 'unsigned'],
    ['rust-bundle-mac', 'darwin', 'arm64', 'ad-hoc'],
  ]) {
    const dir = join(root, artifact)
    const manifestPath = join(dir, 'rust-bundle-manifest.json')
    if (!(await lstat(manifestPath)).isFile()) {
      throw new Error(`missing or non-regular ${artifact} manifest`)
    }
    const manifest = JSON.parse(await readFile(manifestPath, 'utf8'))
    if (
      manifest.schema !== 'seuoffice-rust-bundle/v1' ||
      manifest.mode === 'loopback' ||
      manifest.promotable === false ||
      manifest.sourceSha !== sourceSha ||
      manifest.definitionSha !== candidateDefinitionSha ||
      manifest.workflowRunId !== candidateRunId ||
      manifest.platform !== platform ||
      manifest.arch !== arch ||
      !Array.isArray(manifest.versions) ||
      manifest.versions.length < 1 ||
      manifest.versions.length > 2 ||
      manifest.versions.filter((item) => item?.version === version).length !== 1 ||
      (manifest.versions.length === 2 &&
        (next.runId !== candidateRunId ||
          manifest.versions.filter((item) => item?.version === next.version).length !== 1)) ||
      (next.runId === candidateRunId && manifest.versions.length !== 2)
    ) {
      throw new Error(`invalid ${artifact} manifest identity`)
    }
    const channels = manifest.versions.find((item) => item.version === version).channels
    const matchingPlatforms = receipt.platforms.filter(
      (item) => item?.platform === platform && item.arch === arch,
    )
    if (
      matchingPlatforms.length !== 1 ||
      !Array.isArray(matchingPlatforms[0].channels) ||
      matchingPlatforms[0].channels.length !== 2
    ) {
      throw new Error(`invalid ${platform} migration receipt`)
    }
    const nextPlatforms = next.platforms.filter(
      (item) => item?.platform === platform && item.arch === arch && item.artifact === artifact,
    )
    if (
      nextPlatforms.length !== 1 ||
      !Array.isArray(nextPlatforms[0].channels) ||
      nextPlatforms[0].channels.length !== 2 ||
      !REQUIRED_CHANNELS.every(
        (name) => nextPlatforms[0].channels.filter((item) => item?.channel === name).length === 1,
      )
    ) {
      throw new Error(`invalid ${platform} next migration receipt`)
    }
    if (
      next.runId === candidateRunId &&
      JSON.stringify(manifest.versions.find((item) => item.version === next.version).channels) !==
        JSON.stringify(nextPlatforms[0].channels)
    ) {
      throw new Error(`next ${artifact} manifest mismatch`)
    }
    const nextNames = new Set()
    for (const channel of nextPlatforms[0].channels) {
      const names = expectedChannelEntries(platform, next.version, channel.channel)
      if (
        !(platform === 'win32' ? ['unsigned', 'authenticode'] : ['ad-hoc']).includes(
          channel.signing,
        ) ||
        !Array.isArray(channel.files) ||
        channel.files.length !== names.length
      ) {
        throw new Error(`invalid next ${platform} files or signing`)
      }
      for (const [name, kind] of names) {
        assertCleanFilename(name)
        const matches = channel.files.filter((item) => item?.name === name)
        if (matches.length !== 1) throw new Error(`missing or ambiguous next ${name}`)
        const entry = matches[0]
        if (
          entry.kind !== kind ||
          entry.relativePath !== `${next.version}/${name}` ||
          !SHA256_RE.test(entry.sha256 || '') ||
          !Number.isSafeInteger(entry.bytes) ||
          entry.bytes <= 0
        ) {
          throw new Error(`invalid next entry ${name}`)
        }
        if (nextNames.has(name)) throw new Error(`duplicate next entry ${name}`)
        nextNames.add(name)
        if (next.runId === candidateRunId) {
          const file = join(dir, next.version, name)
          const info = await lstat(file)
          if (!info.isFile() || info.size !== entry.bytes) {
            throw new Error(`invalid size or type ${file}`)
          }
          if ((await digestFile(file, 'sha256', 'hex')) !== entry.sha256) {
            throw new Error(`hash mismatch ${file}`)
          }
        }
      }
    }
    if (next.runId === candidateRunId) {
      const actualNext = await readdir(join(dir, next.version))
      if (actualNext.length !== nextNames.size || actualNext.some((name) => !nextNames.has(name))) {
        throw new Error(`unexpected next files in ${artifact}`)
      }
    }
    if (
      !Array.isArray(channels) ||
      channels.length !== 2 ||
      !REQUIRED_CHANNELS.every(
        (name) => channels.filter((item) => item?.channel === name).length === 1,
      )
    ) {
      throw new Error(`invalid ${artifact} channels`)
    }
    const expectedNames = new Set()
    for (const channel of channels) {
      const expected = expectedChannelEntries(platform, version, channel.channel)
      const matchingChannels = matchingPlatforms[0].channels.filter(
        (item) => item?.channel === channel.channel,
      )
      if (
        matchingChannels.length !== 1 ||
        matchingChannels[0].signing !== channel.signing ||
        !Array.isArray(matchingChannels[0].files) ||
        matchingChannels[0].files.length !== expected.length
      ) {
        throw new Error(`invalid ${platform} ${channel.channel} migration receipt`)
      }
      if (
        channel.signing !== signing ||
        !Array.isArray(channel.files) ||
        channel.files.length !== expected.length
      ) {
        throw new Error(`invalid ${artifact} ${channel.channel} files or signing`)
      }

      const verifiedPayloads = new Map()
      let feedFilePath = null
      let feedFileName = null

      for (const [name, kind] of expected) {
        assertCleanFilename(name)
        const matches = channel.files.filter((entry) => entry?.name === name)
        if (matches.length !== 1) throw new Error(`missing or ambiguous ${name}`)
        const entry = matches[0]
        const receiptFiles = matchingChannels[0].files.filter((item) => item?.name === name)
        if (
          receiptFiles.length !== 1 ||
          ['relativePath', 'sha256', 'bytes', 'kind'].some(
            (key) => receiptFiles[0][key] !== entry[key],
          )
        ) {
          throw new Error(`migration receipt mismatch ${name}`)
        }
        if (
          entry.kind !== kind ||
          entry.relativePath !== `${version}/${name}` ||
          !SHA256_RE.test(entry.sha256 || '') ||
          !Number.isSafeInteger(entry.bytes) ||
          entry.bytes <= 0 ||
          expectedNames.has(name)
        ) {
          throw new Error(`invalid entry ${name}`)
        }
        expectedNames.add(name)
        const file = join(dir, version, name)
        const info = await lstat(file)
        if (!info.isFile() || info.size !== entry.bytes) {
          throw new Error(`invalid size or type ${file}`)
        }
        const actualSha256 = await digestFile(file, 'sha256', 'hex')
        if (actualSha256 !== entry.sha256) {
          throw new Error(`hash mismatch ${file}`)
        }
        if (kind === 'installer' || kind === 'archive') {
          verifiedPayloads.set(name, {
            size: info.size,
            sha512: await digestFile(file, 'sha512', 'base64'),
          })
        } else if (kind === 'feed') {
          feedFilePath = file
          feedFileName = name
        }
        files.push({ file, name, sha256: actualSha256, bytes: info.size })
      }

      // Cross-check the feed YAML against the verified payload bytes on disk.
      const feedText = await readFile(feedFilePath, 'utf8')
      const parsedFeed = parseReleaseFeedYaml(feedText, feedFileName)
      const updatePayloadName = expected.at(-3)[0]
      if (
        parsedFeed.version !== version ||
        parsedFeed.files.length !== verifiedPayloads.size ||
        parsedFeed.path !== updatePayloadName
      ) {
        throw new Error(`invalid feed metadata in ${feedFileName}`)
      }
      const feedMap = new Map(parsedFeed.files.map((item) => [item.url, item]))
      if (
        feedMap.size !== verifiedPayloads.size ||
        parsedFeed.files[0]?.url !== updatePayloadName ||
        parsedFeed.sha512 !== parsedFeed.files[0]?.sha512
      ) {
        throw new Error(`invalid feed file entries in ${feedFileName}`)
      }
      for (const [payloadName, actual] of verifiedPayloads) {
        const feedEntry = feedMap.get(payloadName)
        if (!feedEntry || feedEntry.size !== actual.size || feedEntry.sha512 !== actual.sha512) {
          throw new Error(`feed digest mismatch for ${payloadName} in ${feedFileName}`)
        }
      }
    }
    const top = await readdir(dir)
    const actual = await readdir(join(dir, version))
    if (
      top.length !== manifest.versions.length + 1 ||
      !top.includes(version) ||
      !top.includes('rust-bundle-manifest.json') ||
      (manifest.versions.length === 2 && !top.includes(next.version)) ||
      actual.length !== expectedNames.size ||
      actual.some((name) => !expectedNames.has(name))
    ) {
      throw new Error(`unexpected files in ${artifact}`)
    }
  }

  if (files.length !== 14 || new Set(files.map((item) => item.name)).size !== files.length) {
    throw new Error('duplicate or incomplete release files')
  }
  await mkdir(output, { recursive: true })
  for (const { file, name } of files) {
    await copyFile(file, join(output, name))
  }
  return {
    version,
    sourceSha,
    candidateRunId,
    g6RunId,
    files: files.map(({ name, sha256, bytes }) => ({ name, sha256, bytes })),
  }
}

const isDirectExecution =
  process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href

if (isDirectExecution) {
  const [
    root,
    output,
    version,
    sourceSha,
    candidateDefinitionSha,
    candidateRunId,
    receiptDir,
    g6RunId,
    g6DefinitionSha = candidateDefinitionSha,
  ] = process.argv.slice(2)
  await verifyRustRelease({
    root,
    output,
    version,
    sourceSha,
    candidateDefinitionSha,
    g6DefinitionSha,
    candidateRunId,
    receiptDir,
    g6RunId,
  })
}
