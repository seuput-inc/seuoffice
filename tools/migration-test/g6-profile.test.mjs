import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import * as profileMod from './g6-profile.mjs'

const require = createRequire(import.meta.url)
const scriptPath = fileURLToPath(new URL('g6-profile.mjs', import.meta.url))

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), 'g6-profile-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

function encodeWebKitString(str) {
  const bytes = Buffer.from(str, 'latin1')
  const header = Buffer.alloc(5)
  header.writeUInt32LE(bytes.length, 0)
  header[4] = 1
  return Buffer.concat([header, bytes])
}

function encodeWebKitOriginFile(originUrl) {
  const parsed = new URL(originUrl)
  const scheme = parsed.protocol.slice(0, -1)
  const host = parsed.hostname
  const port = parsed.port ? Number(parsed.port) : null
  const one = () => {
    const parts = [encodeWebKitString(scheme), encodeWebKitString(host)]
    if (port !== null) {
      const p = Buffer.alloc(3)
      p[0] = 1
      p.writeUInt16LE(port, 1)
      parts.push(p)
    } else {
      parts.push(Buffer.from([0]))
    }
    return Buffer.concat(parts)
  }
  return Buffer.concat([one(), one()])
}

function writeWebKitStore(webKitRoot, originUrl, entries) {
  const { DatabaseSync } = require('node:sqlite')
  const hash = 'test-origin-hash'
  const originDir = join(webKitRoot, 'Default', hash, hash)
  const lsDir = join(originDir, 'LocalStorage')
  rmSync(lsDir, { recursive: true, force: true })
  mkdirSync(lsDir, { recursive: true })
  writeFileSync(join(originDir, 'origin'), encodeWebKitOriginFile(originUrl))
  const dbPath = join(lsDir, 'localstorage.sqlite3')
  const db = new DatabaseSync(dbPath)
  try {
    db.exec('PRAGMA journal_mode = WAL')
    db.exec(
      'CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB NOT NULL ON CONFLICT FAIL)',
    )
    const stmt = db.prepare('INSERT INTO ItemTable (key, value) VALUES (?, ?)')
    for (const [k, v] of Object.entries(entries)) {
      stmt.run(k, Buffer.from(v, 'utf16le'))
    }
  } finally {
    db.close()
  }
}

function encodeVarint(n) {
  const out = []
  let v = BigInt(n)
  while (v >= 0x80n) {
    out.push(Number((v & 0x7fn) | 0x80n))
    v >>= 7n
  }
  out.push(Number(v & 0x7fn))
  return Buffer.from(out)
}

const TEST_CRC32C_TABLE = (() => {
  const table = new Uint32Array(256)
  for (let i = 0; i < 256; i++) {
    let c = i
    for (let k = 0; k < 8; k++) c = c & 1 ? 0x82f63b78 ^ (c >>> 1) : c >>> 1
    table[i] = c >>> 0
  }
  return table
})()

function testCrc32cMasked(bytes) {
  let c = 0xffffffff
  for (let i = 0; i < bytes.length; i++) c = TEST_CRC32C_TABLE[(c ^ bytes[i]) & 0xff] ^ (c >>> 8)
  const crc = (c ^ 0xffffffff) >>> 0
  return ((((crc >>> 15) | (crc << 17)) >>> 0) + 0xa282ead8) >>> 0
}

function leveldbLogRecord(payload, { crc = null } = {}) {
  const kind = Buffer.from([1])
  const header = Buffer.alloc(7)
  header.writeUInt32LE(crc ?? testCrc32cMasked(Buffer.concat([kind, payload])), 0)
  header.writeUInt16LE(payload.length, 4)
  header[6] = 1
  return Buffer.concat([header, payload])
}

function writeWebView2LevelDb(
  ebWebViewRoot,
  originUrl,
  entries,
  { corruptManifestCrc = null, corruptWalCrc = null } = {},
) {
  const storeDir = join(ebWebViewRoot, 'Default', 'Local Storage', 'leveldb')
  rmSync(storeDir, { recursive: true, force: true })
  mkdirSync(storeDir, { recursive: true })
  const cmpName = Buffer.from('leveldb.BytewiseComparator', 'utf8')
  const manifestEdit = Buffer.concat([
    Buffer.from([1]),
    encodeVarint(cmpName.length),
    cmpName,
    Buffer.from([2]),
    encodeVarint(2), // kLogNumber
    Buffer.from([3]),
    encodeVarint(3), // kNextFileNumber
    Buffer.from([4]),
    encodeVarint(Object.keys(entries).length), // kLastSequence
  ])
  writeFileSync(
    join(storeDir, 'MANIFEST-000001'),
    leveldbLogRecord(manifestEdit, { crc: corruptManifestCrc }),
  )
  writeFileSync(join(storeDir, 'CURRENT'), 'MANIFEST-000001\n')

  const ops = []
  for (const [k, v] of Object.entries(entries)) {
    const dbKey = Buffer.concat([
      Buffer.from(`_${originUrl}\0`, 'utf8'),
      Buffer.from([1]),
      Buffer.from(k, 'latin1'),
    ])
    const dbVal = Buffer.concat([Buffer.from([1]), Buffer.from(v, 'latin1')])
    ops.push(
      Buffer.concat([
        Buffer.from([1]), // KIND_VALUE
        encodeVarint(dbKey.length),
        dbKey,
        encodeVarint(dbVal.length),
        dbVal,
      ]),
    )
  }
  const batchHeader = Buffer.alloc(12)
  batchHeader.writeBigUInt64LE(1n, 0)
  batchHeader.writeUInt32LE(ops.length, 8)
  writeFileSync(
    join(storeDir, '000002.log'),
    leveldbLogRecord(Buffer.concat([batchHeader, ...ops]), { crc: corruptWalCrc }),
  )
}

function buildLevelDbBlock(pairs) {
  const parts = []
  for (const [k, v] of pairs) {
    parts.push(encodeVarint(0), encodeVarint(k.length), encodeVarint(v.length), k, v)
  }
  const restarts = Buffer.alloc(8)
  restarts.writeUInt32LE(0, 0)
  restarts.writeUInt32LE(1, 4)
  parts.push(restarts)
  return Buffer.concat(parts)
}

function wrapTableBlock(raw, { crc = null } = {}) {
  const compression = Buffer.from([0])
  const trailer = Buffer.alloc(5)
  trailer[0] = 0
  trailer.writeUInt32LE(crc ?? testCrc32cMasked(Buffer.concat([raw, compression])), 1)
  return Buffer.concat([raw, trailer])
}

function writeWebView2LevelDbTable(
  ebWebViewRoot,
  originUrl,
  entries,
  { corruptBlockCrc = null, corruptMetaindexCrc = null, corruptFilterCrc = null } = {},
) {
  const storeDir = join(ebWebViewRoot, 'Default', 'Local Storage', 'leveldb')
  rmSync(storeDir, { recursive: true, force: true })
  mkdirSync(storeDir, { recursive: true })

  const rows = Object.entries(entries)
    .map(([k, v], idx) => {
      const userKey = Buffer.concat([
        Buffer.from(`_${originUrl}\0`, 'utf8'),
        Buffer.from([1]),
        Buffer.from(k, 'latin1'),
      ])
      const tag = Buffer.alloc(8)
      tag.writeBigUInt64LE((BigInt(idx + 1) << 8n) | 1n, 0)
      const internalKey = Buffer.concat([userKey, tag])
      const dbVal = Buffer.concat([Buffer.from([1]), Buffer.from(v, 'latin1')])
      return [internalKey, dbVal]
    })
    .sort((a, b) => Buffer.compare(a[0], b[0]))

  const dataRaw = buildLevelDbBlock(rows)
  const dataWrapped = wrapTableBlock(dataRaw, { crc: corruptBlockCrc })
  const filterRaw = Buffer.from([0x01, 0x02, 0x03, 0x04, 0x00, 0x00, 0x00, 0x00, 0x0b])
  const filterWrapped = wrapTableBlock(filterRaw, { crc: corruptFilterCrc })
  const filterOffset = dataWrapped.length
  const filterHandle = Buffer.concat([encodeVarint(filterOffset), encodeVarint(filterRaw.length)])
  const metaRaw = buildLevelDbBlock([
    [Buffer.from('filter.leveldb.BuiltinBloomFilter2', 'utf8'), filterHandle],
  ])
  const metaWrapped = wrapTableBlock(metaRaw, { crc: corruptMetaindexCrc })
  const dataHandle = Buffer.concat([encodeVarint(0), encodeVarint(dataRaw.length)])
  const indexRaw = buildLevelDbBlock([[rows.at(-1)[0], dataHandle]])
  const indexWrapped = wrapTableBlock(indexRaw)

  const metaOffset = filterOffset + filterWrapped.length
  const indexOffset = metaOffset + metaWrapped.length
  const footer = Buffer.alloc(48)
  const handles = Buffer.concat([
    encodeVarint(metaOffset),
    encodeVarint(metaRaw.length),
    encodeVarint(indexOffset),
    encodeVarint(indexRaw.length),
  ])
  handles.copy(footer, 0)
  footer.writeBigUInt64LE(0xdb4775248b80fb57n, 40)

  const tableBytes = Buffer.concat([dataWrapped, filterWrapped, metaWrapped, indexWrapped, footer])
  writeFileSync(join(storeDir, '000005.ldb'), tableBytes)

  const cmpName = Buffer.from('leveldb.BytewiseComparator', 'utf8')
  const smallest = rows[0][0]
  const largest = rows.at(-1)[0]
  const manifestEdit = Buffer.concat([
    Buffer.from([1]),
    encodeVarint(cmpName.length),
    cmpName,
    Buffer.from([2]),
    encodeVarint(6), // kLogNumber
    Buffer.from([3]),
    encodeVarint(7), // kNextFileNumber
    Buffer.from([4]),
    encodeVarint(rows.length), // kLastSequence
    Buffer.from([7]),
    encodeVarint(0), // level 0
    encodeVarint(5), // table 5
    encodeVarint(tableBytes.length),
    encodeVarint(smallest.length),
    smallest,
    encodeVarint(largest.length),
    largest,
  ])
  writeFileSync(join(storeDir, 'MANIFEST-000001'), leveldbLogRecord(manifestEdit))
  writeFileSync(join(storeDir, 'CURRENT'), 'MANIFEST-000001\n')
}

test('seedProfile requires platform sealing, forbids plaintext AI keys, and does not hack LevelDB files', (t) => {
  const root = scratch(t)
  const profile = join(root, 'profile')
  const project = join(root, 'project')
  const doc = join(root, 'sample.docx')
  writeFileSync(doc, 'synthetic-docx-bytes')

  // P1-1: seedProfile must refuse to seed without a platform seal callback.
  assert.throws(
    () => profileMod.seedProfile({ profileDir: profile, projectDir: project, docPath: doc }),
    /seal/i,
  )

  // P1-1: seedProfile must refuse a seal callback that returns plaintext.
  assert.throws(
    () =>
      profileMod.seedProfile({
        profileDir: profile,
        projectDir: project,
        docPath: doc,
        seal: (plain) => plain,
      }),
    /sealed:v1:/i,
  )

  const dpapiKeyHex = randomBytes(32).toString('hex')
  const fixture = profileMod.seedProfile({
    profileDir: profile,
    projectDir: project,
    docPath: doc,
    seal: (plain) => profileMod.sealWindowsV10(plain, dpapiKeyHex),
  })

  // P0-5: seedProfile must NOT directly write Chromium LevelDB binary files.
  assert.equal(
    existsSync(join(profile, 'Partitions', 'ieum-diagram', 'Local Storage', 'leveldb')),
    false,
    'seedProfile must not fabricate LevelDB binary files under Partitions/ieum-diagram',
  )
  assert.equal(
    existsSync(join(profile, 'Local Storage', 'leveldb')),
    false,
    'seedProfile must not overwrite Electron Local Storage LevelDB binary files',
  )
  assert.equal(fixture.localStorage?.electronOrigin, 'file://')
  assert.deepEqual(fixture.localStorage?.nativeOrigins, [
    'genoffice-app-shell://localhost',
    'http://genoffice-app-shell.localhost',
  ])
  assert.equal(fixture.localStorage?.key, 'g6.migration.marker')
  assert.match(fixture.localStorage?.value ?? '', /^G6-LS-/)

  // P1-1: ai-settings.json on disk must start sealed (never plaintext).
  const aiPath = join(profile, 'ai-settings.json')
  const ai = JSON.parse(readFileSync(aiPath, 'utf8'))
  assert.match(ai.providers.openai.apiKey, /^sealed:v1:/)
  assert.notEqual(ai.providers.openai.apiKey, fixture.aiKey.plain)
  assert.equal(
    profileMod.unsealWindowsV10(ai.providers.openai.apiKey, dpapiKeyHex),
    fixture.aiKey.plain,
  )

  // Rollback verify (skipLocalStorageImport: true) passes with exact Windows unseal key.
  const rollbackCheck = profileMod.verifyProfile({
    profileDir: profile,
    fixture,
    skipLocalStorageImport: true,
    unseal: (value) => profileMod.unsealWindowsV10(value, dpapiKeyHex),
    platform: 'win32',
  })
  assert.deepEqual(rollbackCheck, {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport: false,
  })

  // P1-1: plaintext AI key in ai-settings.json MUST FAIL CLOSED!
  ai.providers.openai.apiKey = fixture.aiKey.plain
  writeFileSync(aiPath, JSON.stringify(ai, null, 2))
  assert.throws(
    () =>
      profileMod.verifyProfile({
        profileDir: profile,
        fixture,
        skipLocalStorageImport: true,
        unseal: (value) => profileMod.unsealWindowsV10(value, dpapiKeyHex),
        platform: 'win32',
      }),
    /sealed:v1:|plaintext/i,
    'plaintext AI key must never pass verifyProfile',
  )
})

test('verifyProfile cross-checks localstorage-import-v1.json AND real macOS WKWebView origin SQLite storage', (t) => {
  const root = scratch(t)
  const profile = join(root, 'profile')
  const project = join(root, 'project')
  const doc = join(root, 'sample.docx')
  const webKitRoot = join(root, 'webkit-data')
  writeFileSync(doc, 'synthetic-docx-bytes')

  const keychainPassword = 'g6-test-mac-keychain-pw'
  const fixture = profileMod.seedProfile({
    profileDir: profile,
    projectDir: project,
    docPath: doc,
    seal: (plain) => profileMod.sealMacosV10(plain, keychainPassword),
  })
  const expectedOrigin = 'genoffice-app-shell://localhost'

  // Write valid localstorage-import-v1.json cache ONLY (no real WKWebView storage yet).
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({
      version: 1,
      origins: { [expectedOrigin]: { [fixture.localStorage.key]: fixture.localStorage.value } },
    }),
  )

  // P0-5: cache-only without actual WKWebView origin storage MUST FAIL CLOSED!
  assert.throws(
    () =>
      profileMod.verifyProfile({
        profileDir: profile,
        fixture,
        unseal: (v) => profileMod.unsealMacosV10(v, keychainPassword),
        tauriStorageDir: webKitRoot,
        platform: 'darwin',
      }),
    /WKWebView|origin storage|native/i,
  )

  // WKWebView storage has marker WITHOUT __seuoffice_localstorage_import_v1 flag -> MUST FAIL CLOSED!
  writeWebKitStore(webKitRoot, expectedOrigin, {
    [fixture.localStorage.key]: fixture.localStorage.value,
  })
  assert.throws(
    () =>
      profileMod.verifyProfile({
        profileDir: profile,
        fixture,
        unseal: (v) => profileMod.unsealMacosV10(v, keychainPassword),
        tauriStorageDir: webKitRoot,
        platform: 'darwin',
      }),
    /__seuoffice_localstorage_import_v1/i,
  )

  // WKWebView storage has flag + exact marker for genoffice-app-shell://localhost -> PASSES!
  writeWebKitStore(webKitRoot, expectedOrigin, {
    __seuoffice_localstorage_import_v1: '1',
    [fixture.localStorage.key]: fixture.localStorage.value,
  })
  const result = profileMod.verifyProfile({
    profileDir: profile,
    fixture,
    unseal: (v) => profileMod.unsealMacosV10(v, keychainPassword),
    tauriStorageDir: webKitRoot,
    platform: 'darwin',
  })
  assert.deepEqual(result, {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport: true,
  })

  // Wrong keychain password must fail closed.
  assert.throws(
    () =>
      profileMod.verifyProfile({
        profileDir: profile,
        fixture,
        unseal: (v) => profileMod.unsealMacosV10(v, 'wrong-password'),
        tauriStorageDir: webKitRoot,
        platform: 'darwin',
      }),
    /AI key/i,
  )
})

test('verifyProfile cross-checks localstorage-import-v1.json AND real Windows WebView2 origin LevelDB storage', (t) => {
  const root = scratch(t)
  const profile = join(root, 'profile')
  const project = join(root, 'project')
  const doc = join(root, 'sample.docx')
  const ebWebView = join(root, 'EBWebView')
  writeFileSync(doc, 'synthetic-docx-bytes')

  const dpapiKeyHex = randomBytes(32).toString('hex')
  const fixture = profileMod.seedProfile({
    profileDir: profile,
    projectDir: project,
    docPath: doc,
    seal: (plain) => profileMod.sealWindowsV10(plain, dpapiKeyHex),
  })
  const expectedOrigin = 'http://genoffice-app-shell.localhost'

  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({
      version: 1,
      origins: { [expectedOrigin]: { [fixture.localStorage.key]: fixture.localStorage.value } },
    }),
  )

  // Cache-only without real WebView2 storage MUST FAIL CLOSED!
  assert.throws(
    () =>
      profileMod.verifyProfile({
        profileDir: profile,
        fixture,
        unseal: (v) => profileMod.unsealWindowsV10(v, dpapiKeyHex),
        tauriStorageDir: ebWebView,
        platform: 'win32',
      }),
    /WebView2|origin storage|native/i,
  )

  // WebView2 storage with wrong marker value MUST FAIL CLOSED!
  writeWebView2LevelDb(ebWebView, expectedOrigin, {
    __seuoffice_localstorage_import_v1: '1',
    [fixture.localStorage.key]: 'G6-LS-wrong',
  })
  assert.throws(
    () =>
      profileMod.verifyProfile({
        profileDir: profile,
        fixture,
        unseal: (v) => profileMod.unsealWindowsV10(v, dpapiKeyHex),
        tauriStorageDir: ebWebView,
        platform: 'win32',
      }),
    /marker|origin/i,
  )

  // WebView2 storage with exact marker + import flag -> PASSES!
  writeWebView2LevelDb(ebWebView, expectedOrigin, {
    __seuoffice_localstorage_import_v1: '1',
    [fixture.localStorage.key]: fixture.localStorage.value,
  })
  const result = profileMod.verifyProfile({
    profileDir: profile,
    fixture,
    unseal: (v) => profileMod.unsealWindowsV10(v, dpapiKeyHex),
    tauriStorageDir: ebWebView,
    platform: 'win32',
  })
  assert.deepEqual(result, {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport: true,
  })
})

test('CLI rejects secrets passed on argv and supports stdin / 0600 secret files', (t) => {
  const root = scratch(t)
  const profile = join(root, 'profile')
  const project = join(root, 'project')
  const doc = join(root, 'sample.docx')
  const fixturePath = join(root, 'fixture.json')
  const webKitRoot = join(root, 'webkit-data')
  writeFileSync(doc, 'synthetic-docx-bytes')

  const pw = 'g6-cli-secret-pw'
  const dpapiHex = randomBytes(32).toString('hex')

  // Secrets on CLI argv MUST be rejected.
  const badWinArgv = spawnSync(
    process.execPath,
    [
      scriptPath,
      'verify',
      '--profile',
      profile,
      '--fixture',
      fixturePath,
      '--dpapi-key-hex',
      dpapiHex,
    ],
    { encoding: 'utf8' },
  )
  assert.notEqual(badWinArgv.status, 0, '--dpapi-key-hex on argv must be rejected')
  assert.match(badWinArgv.stderr, /argv|stdin|file/i)

  const badMacArgv = spawnSync(
    process.execPath,
    [
      scriptPath,
      'verify',
      '--profile',
      profile,
      '--fixture',
      fixturePath,
      '--macos-keychain-password',
      pw,
    ],
    { encoding: 'utf8' },
  )
  assert.notEqual(badMacArgv.status, 0, '--macos-keychain-password on argv must be rejected')
  assert.match(badMacArgv.stderr, /argv|stdin|file/i)

  // Seeding via stdin succeeds and writes sealed AI key.
  const seeded = spawnSync(
    process.execPath,
    [
      scriptPath,
      'seed',
      '--profile',
      profile,
      '--project',
      project,
      '--doc',
      doc,
      '--out',
      fixturePath,
      '--macos-keychain-password-stdin',
    ],
    { input: `${pw}\n`, encoding: 'utf8' },
  )
  assert.equal(seeded.status, 0, seeded.stderr)
  const fixture = JSON.parse(readFileSync(fixturePath, 'utf8'))
  const expectedOrigin = 'genoffice-app-shell://localhost'
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({
      version: 1,
      origins: { [expectedOrigin]: { [fixture.localStorage.key]: fixture.localStorage.value } },
    }),
  )
  writeWebKitStore(webKitRoot, expectedOrigin, {
    __seuoffice_localstorage_import_v1: '1',
    [fixture.localStorage.key]: fixture.localStorage.value,
  })

  // Verifying via stdin succeeds.
  const verifiedStdin = spawnSync(
    process.execPath,
    [
      scriptPath,
      'verify',
      '--profile',
      profile,
      '--fixture',
      fixturePath,
      '--macos-keychain-password-stdin',
      '--tauri-storage-dir',
      webKitRoot,
      '--platform',
      'darwin',
    ],
    { input: `${pw}\n`, encoding: 'utf8' },
  )
  assert.equal(verifiedStdin.status, 0, verifiedStdin.stderr)

  // World-readable secret file is rejected on POSIX; 0600 secret file succeeds on POSIX,
  // while Windows explicitly refuses secret files and requires stdin-only input.
  const secretFile = join(root, 'secret.txt')
  writeFileSync(secretFile, `${pw}\n`)
  if (process.platform !== 'win32') {
    chmodSync(secretFile, 0o644)
    const badPerm = spawnSync(
      process.execPath,
      [
        scriptPath,
        'verify',
        '--profile',
        profile,
        '--fixture',
        fixturePath,
        '--macos-keychain-password-file',
        secretFile,
        '--tauri-storage-dir',
        webKitRoot,
        '--platform',
        'darwin',
      ],
      { encoding: 'utf8' },
    )
    assert.notEqual(badPerm.status, 0, 'non-0600 secret file must be rejected')
    chmodSync(secretFile, 0o600)
    const verifiedFile = spawnSync(
      process.execPath,
      [
        scriptPath,
        'verify',
        '--profile',
        profile,
        '--fixture',
        fixturePath,
        '--macos-keychain-password-file',
        secretFile,
        '--tauri-storage-dir',
        webKitRoot,
        '--platform',
        'darwin',
      ],
      { encoding: 'utf8' },
    )
    assert.equal(verifiedFile.status, 0, verifiedFile.stderr)
  }

  // P1-1: Windows must reject --dpapi-key-file and --macos-keychain-password-file and require stdin only.
  const dpapiFile = join(root, 'dpapi.hex')
  writeFileSync(dpapiFile, `${dpapiHex}\n`)
  if (process.platform !== 'win32') chmodSync(dpapiFile, 0o600)
  assert.throws(
    () => profileMod.readSecretFromFile(dpapiFile, 'win32'),
    /Windows.*stdin|Refusing secret file/i,
  )
  const winFileCli = spawnSync(
    process.execPath,
    [
      scriptPath,
      'verify',
      '--profile',
      profile,
      '--fixture',
      fixturePath,
      '--dpapi-key-file',
      dpapiFile,
      '--platform',
      'win32',
    ],
    { encoding: 'utf8' },
  )
  assert.notEqual(winFileCli.status, 0, 'Windows CLI must refuse --dpapi-key-file')
  assert.match(winFileCli.stderr, /Windows.*stdin|Refusing secret file/i)
})

test('WebView2 LevelDB reader strictly verifies masked CRC32C on WAL, MANIFEST, and SSTable blocks', (t) => {
  assert.equal(profileMod.crc32c(Buffer.from('123456789')), 0xe3069283)

  const root = scratch(t)
  const profile = join(root, 'profile')
  const project = join(root, 'project')
  const doc = join(root, 'sample.docx')
  const ebWebView = join(root, 'EBWebView')
  writeFileSync(doc, 'synthetic-docx-bytes')

  const dpapiKeyHex = randomBytes(32).toString('hex')
  const fixture = profileMod.seedProfile({
    profileDir: profile,
    projectDir: project,
    docPath: doc,
    seal: (plain) => profileMod.sealWindowsV10(plain, dpapiKeyHex),
  })
  const expectedOrigin = 'http://genoffice-app-shell.localhost'
  const validEntries = {
    __seuoffice_localstorage_import_v1: '1',
    [fixture.localStorage.key]: fixture.localStorage.value,
  }
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({
      version: 1,
      origins: { [expectedOrigin]: { [fixture.localStorage.key]: fixture.localStorage.value } },
    }),
  )

  const runVerify = () =>
    profileMod.verifyProfile({
      profileDir: profile,
      fixture,
      unseal: (v) => profileMod.unsealWindowsV10(v, dpapiKeyHex),
      tauriStorageDir: ebWebView,
      platform: 'win32',
    })

  // Valid WAL masked CRC32C passes.
  writeWebView2LevelDb(ebWebView, expectedOrigin, validEntries)
  assert.equal(runVerify().localStorageImport, true)

  // Corrupted WAL record with CRC=0 must FAIL closed!
  writeWebView2LevelDb(ebWebView, expectedOrigin, validEntries, { corruptWalCrc: 0 })
  assert.throws(runVerify, /CRC32C/i, 'WAL record with CRC=0 must fail closed')

  // Corrupted MANIFEST record with CRC=0 must FAIL closed!
  writeWebView2LevelDb(ebWebView, expectedOrigin, validEntries, { corruptManifestCrc: 0 })
  assert.throws(runVerify, /CRC32C/i, 'MANIFEST record with CRC=0 must fail closed')

  // Valid SSTable (.ldb) masked CRC32C passes.
  writeWebView2LevelDbTable(ebWebView, expectedOrigin, validEntries)
  assert.equal(runVerify().localStorageImport, true)

  // Corrupted SSTable data block with CRC=0 must FAIL closed!
  writeWebView2LevelDbTable(ebWebView, expectedOrigin, validEntries, { corruptBlockCrc: 0 })
  assert.throws(runVerify, /CRC32C/i, 'SSTable block with CRC=0 must fail closed')

  // Corrupted SSTable metaindex block with CRC=0 must FAIL closed!
  writeWebView2LevelDbTable(ebWebView, expectedOrigin, validEntries, { corruptMetaindexCrc: 0 })
  assert.throws(runVerify, /CRC32C/i, 'SSTable metaindex block with CRC=0 must fail closed')

  // Corrupted SSTable filter/meta block referenced by metaindex with CRC=0 must FAIL closed!
  writeWebView2LevelDbTable(ebWebView, expectedOrigin, validEntries, { corruptFilterCrc: 0 })
  assert.throws(runVerify, /CRC32C/i, 'SSTable filter block with CRC=0 must fail closed')
})

test('seedElectronLocalStorage and verifyElectronLocalStorage verify real localStorage.setItem and reopen persistence', async () => {
  const store = new Map()
  const fakeEval = async (_port, _global, expr) => {
    const fn = new Function('window', 'location', `return (${expr})`)
    const fakeWindow = {
      localStorage: {
        setItem: (k, v) => store.set(String(k), String(v)),
        getItem: (k) => (store.has(String(k)) ? store.get(String(k)) : null),
      },
    }
    return fn(fakeWindow, { protocol: 'file:' })
  }

  const lsFixture = await profileMod.seedElectronLocalStorage({
    port: 9229,
    evaluateFn: fakeEval,
  })
  assert.equal(lsFixture.electronOrigin, 'file://')
  assert.equal(lsFixture.key, 'g6.migration.marker')
  assert.match(lsFixture.value, /^G6-LS-/)
  assert.equal(store.get(lsFixture.key), lsFixture.value)

  // Reopen check succeeds when Electron preserved the value.
  await profileMod.verifyElectronLocalStorage({
    port: 9229,
    localStorage: lsFixture,
    evaluateFn: fakeEval,
  })

  // Reopen check fails closed if value was lost across Electron restart.
  store.delete(lsFixture.key)
  await assert.rejects(
    () =>
      profileMod.verifyElectronLocalStorage({
        port: 9229,
        localStorage: lsFixture,
        evaluateFn: fakeEval,
      }),
    /localStorage|reopen|marker/i,
  )
})

test('g6-mac.sh seeds Electron localStorage via temporary loopback CDP, reopens non-CDP, and passes macOS keychain password via stdin only', () => {
  const macScript = readFileSync(join(import.meta.dirname, 'g6-mac.sh'), 'utf8')
  assert.doesNotMatch(
    macScript,
    /--macos-keychain-password\b(?!-stdin|-file)/,
    'g6-mac.sh must never pass keychain password on CLI argv',
  )
  assert.doesNotMatch(
    macScript,
    /add-generic-password[^\n]*\s-A\b/,
    'g6-mac.sh must not weaken macOS keychain ACLs with -A',
  )
  assert.match(macScript, /g6-profile\.mjs"\s+seed-ls\b/)
  assert.match(macScript, /g6-profile\.mjs"\s+verify-ls\b/)
  assert.match(macScript, /--macos-keychain-password-stdin/)
  assert.match(macScript, /--ls-file/)
  assert.match(macScript, /--wait-storage-seconds/)
  assert.match(macScript, /Library\/WebKit\/com\.seuput\.seuoffice/)
  assert.match(macScript, /security\s+find-generic-password\s+-s\s+"seuoffice Safe Storage"/)
  assert.match(macScript, /--remote-debugging-port=9229/)
})

test('seedNativeLocalStorage puts the marker in the import cache a Tauri origin applies, keeping what is there', (t) => {
  const profile = join(scratch(t), 'profile')
  mkdirSync(profile)
  const cache = join(profile, 'localstorage-import-v1.json')
  // what a Tauri origin's first start leaves without an Electron store: an empty import
  writeFileSync(
    cache,
    JSON.stringify({
      version: 1,
      origins: { 'genoffice-app-shell://localhost': { kept: 'yes' } },
    }),
  )
  const spec = profileMod.seedNativeLocalStorage({ profileDir: profile })
  assert.equal(spec.electronOrigin, null)
  assert.equal(spec.key, 'g6.migration.marker')
  assert.match(spec.value, /^G6-LS-/)
  const written = JSON.parse(readFileSync(cache, 'utf8'))
  assert.equal(written.version, 1)
  assert.deepEqual(written.origins['genoffice-app-shell://localhost'], {
    kept: 'yes',
    [spec.key]: spec.value,
  })
  assert.deepEqual(written.origins['http://genoffice-app-shell.localhost'], {
    [spec.key]: spec.value,
  })
  assert.equal(existsSync(`${cache}.tmp`), false)

  // the fixture says the marker came from no Electron origin
  const doc = join(scratch(t), 'doc.docx')
  writeFileSync(doc, 'docx')
  const fixture = profileMod.seedProfile({
    profileDir: profile,
    projectDir: join(scratch(t), 'project'),
    docPath: doc,
    seal: (plain) => profileMod.sealWindowsV10(plain, randomBytes(32).toString('hex')),
    localStorage: spec,
  })
  assert.equal(fixture.localStorage.electronOrigin, null)
  assert.equal(fixture.localStorage.value, spec.value)
})

test('seedNativeLocalStorage refuses a cache the origin would ignore and rebuild', (t) => {
  const profile = scratch(t)
  const cache = join(profile, 'localstorage-import-v1.json')
  writeFileSync(cache, JSON.stringify({ version: 2, origins: {} }))
  assert.throws(() => profileMod.seedNativeLocalStorage({ profileDir: profile }), /version 1/)
  writeFileSync(
    cache,
    JSON.stringify({ version: 1, origins: { 'http://genoffice-app-shell.localhost': 'x' } }),
  )
  assert.throws(() => profileMod.seedNativeLocalStorage({ profileDir: profile }), /not an object/)
})

test('g6-profile.mjs seed-native-ls writes the cache and the marker spec seed --ls-file reads', (t) => {
  const dir = scratch(t)
  const profile = join(dir, 'profile')
  const out = join(dir, 'ls.json')
  const res = spawnSync(
    process.execPath,
    [scriptPath, 'seed-native-ls', '--profile', profile, '--out', out],
    {
      encoding: 'utf8',
    },
  )
  assert.equal(res.status, 0, res.stderr)
  const spec = JSON.parse(readFileSync(out, 'utf8'))
  const cache = JSON.parse(readFileSync(join(profile, 'localstorage-import-v1.json'), 'utf8'))
  for (const origin of spec.nativeOrigins) assert.equal(cache.origins[origin][spec.key], spec.value)
})
