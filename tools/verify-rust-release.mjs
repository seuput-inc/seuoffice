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

const SHA256_RE = /^[a-f0-9]{64}$/
const SHA40_RE = /^[a-f0-9]{40}$/
const SEMVER_RE = /^\d+\.\d+\.\d+$/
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

/**
 * Validate a promotable G6 migration receipt directory against expected
 * candidate and G6 run identities. Fails closed on missing, baseline-only,
 * loopback, non-promotable, or mismatched receipts.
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
    receipt.promotable === false ||
    receipt.mode === 'loopback' ||
    receipt.g6 === 'NOT_TESTED' ||
    receipt.g6 === 'BLOCKED'
  ) {
    throw new Error('migration receipt is not promotable')
  }
  if (
    receipt.schema !== 'seuoffice-rust-migration/v2' ||
    receipt.sourceSha !== sourceSha ||
    receipt.definitionSha !== g6DefinitionSha ||
    receipt.workflowRunId !== g6RunId ||
    receipt.candidateRunId !== candidateRunId ||
    receipt.version !== version ||
    !Array.isArray(receipt.platforms) ||
    receipt.platforms.length !== 2
  ) {
    throw new Error('invalid migration receipt identity')
  }

  const next = receipt.next
  const currentParts = parseVersion(version)
  const nextParts = parseVersion(next?.version)
  if (
    !isGreaterVersion(nextParts, currentParts) ||
    !POSITIVE_INT_RE.test(next.runId || '') ||
    !SHA40_RE.test(next.sourceSha || '') ||
    !SHA40_RE.test(next.definitionSha || '') ||
    !Array.isArray(next.platforms) ||
    next.platforms.length !== 2 ||
    (next.runId === candidateRunId &&
      (next.sourceSha !== sourceSha || next.definitionSha !== candidateDefinitionSha))
  ) {
    throw new Error('invalid next candidate identity')
  }
  if (
    !Array.isArray(receipt.origins) ||
    receipt.origins.length < 1 ||
    receipt.origins.some((origin) => typeof origin !== 'string' || !origin) ||
    new Set(receipt.origins).size !== receipt.origins.length ||
    !Array.isArray(receipt.results) ||
    receipt.results.length !== receipt.origins.length * 5
  ) {
    throw new Error('invalid migration result set')
  }

  for (const origin of receipt.origins) {
    for (const [platform, fault] of [
      ['darwin', null],
      ...['none', 'kill-installer', 'block-start', 'lock-file'].map((f) => ['win32', f]),
    ]) {
      const matches = receipt.results.filter(
        (item) =>
          item?.platform === platform &&
          item.result?.from === origin &&
          (platform === 'darwin' || item.result.fault === fault),
      )
      if (matches.length !== 1) {
        throw new Error(`missing migration result ${origin}/${platform}/${fault}`)
      }
      const result = matches[0].result
      const actualNext = next.platforms.find((item) => item?.platform === platform)
      const actualCandidate = receipt.platforms.find((item) => item?.platform === platform)
      const arch = platform === 'win32' ? 'x64' : 'arm64'
      const artifact = platform === 'win32' ? 'rust-bundle-win' : 'rust-bundle-mac'
      for (const [item, identity, stored] of [
        [
          result.toReceipt,
          { runId: candidateRunId, version, sourceSha, definitionSha: candidateDefinitionSha },
          actualCandidate,
        ],
        [result.nextReceipt, next, actualNext],
      ]) {
        if (
          !item ||
          !stored ||
          item.platform !== platform ||
          item.arch !== arch ||
          item.artifact !== artifact ||
          item.channel !== 'latest' ||
          ['runId', 'version', 'sourceSha', 'definitionSha'].some(
            (key) => item[key] !== identity[key],
          ) ||
          JSON.stringify(item.channels) !== JSON.stringify(stored.channels)
        ) {
          throw new Error(`inconsistent ${platform} migration evidence`)
        }
      }
      if (
        result.to !== version ||
        result.next !== next.version ||
        result.passed !== true ||
        result.skipped ||
        result.failure
      ) {
        throw new Error(`failed migration ${origin}/${platform}/${fault}`)
      }
      if (platform === 'darwin') {
        if (
          !Array.isArray(result.checks) ||
          ![
            'profile-initially-absent',
            'seeded',
            'candidate-ui-data',
            'second-update-ui-data',
          ].every((step) => result.checks.includes(step))
        ) {
          throw new Error(`incomplete mac migration ${origin}`)
        }
      } else {
        if (!Array.isArray(result.steps)) {
          throw new Error(`missing Windows steps ${origin}/${fault}`)
        }
        const required = [
          'profile',
          'installed',
          'seeded',
          'installer-started',
          'after-install',
          'checked',
        ]
        if (fault === 'none') {
          required.push('installer-ended', 'second-update-download', 'second-update')
        }
        if (fault === 'kill-installer') required.push('installer-killed', 'sign-in-recovery')
        if (fault === 'block-start') required.push('installer-ended')
        if (fault === 'lock-file') required.push('file-held', 'installer-ended')
        if (
          !required.every((name) => result.steps.some((step) => step?.step === name)) ||
          (fault === 'none' &&
            !result.steps.some(
              (step) => step?.step === 'second-update' && step.data?.version === next.version,
            ))
        ) {
          throw new Error(`incomplete Windows migration ${origin}/${fault}`)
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
      !['latest', 'stable'].every(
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
      (item) =>
        item?.platform === platform &&
        item.arch === arch &&
        item.artifact === artifact &&
        item.channel === 'latest',
    )
    if (
      nextPlatforms.length !== 1 ||
      !Array.isArray(nextPlatforms[0].channels) ||
      nextPlatforms[0].channels.length !== 2 ||
      !['latest', 'stable'].every(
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
      !['latest', 'stable'].every(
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
