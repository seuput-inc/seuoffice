// Seeds and verifies stage 3 migration §1 data (settings, AI key, project chat,
// crash-recovery copy, and Tauri localStorage import cache) without CDP or
// mock-keychain overrides.
import { createDecipheriv, createHash, pbkdf2Sync, randomUUID } from 'node:crypto'
import {
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from 'node:fs'
import { basename, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'

const PROJECT_ID = 'g6-mig-proj'
const PROJECT_NAME = 'G6 Migration Project'
const CHAT_ID = 'g6-mig-chat'
const CHAT_TITLE = 'G6 Migration Chat'
const INSTALL_ID = 'g6-install'
const RECOVERY_ID = 'g6-mig-rec'
const RECOVERY_TITLE = 'G6 Migration Recovery'
const LOCALSTORAGE_ELECTRON_ORIGIN = 'genoffice-app://diagram'
const LOCALSTORAGE_NATIVE_ORIGINS = [
  'genoffice-app-diagram://localhost',
  'http://genoffice-app-diagram.localhost',
]
const LOCALSTORAGE_MARKER_KEY = 'g6.migration.marker'

// CRC32C (Castagnoli) table + LevelDB masking for Chromium LevelDB log records.
const CRC32C_TABLE = (() => {
  const table = new Uint32Array(256)
  for (let i = 0; i < 256; i++) {
    let c = i
    for (let k = 0; k < 8; k++) c = c & 1 ? 0x82f63b78 ^ (c >>> 1) : c >>> 1
    table[i] = c >>> 0
  }
  return table
})()

function crc32cMasked(bytes) {
  let c = 0xffffffff
  for (const byte of bytes) c = CRC32C_TABLE[(c ^ byte) & 0xff] ^ (c >>> 8)
  const crc = (c ^ 0xffffffff) >>> 0
  return ((((crc >>> 15) | (crc << 17)) >>> 0) + 0xa282ead8) >>> 0
}

function encodeVarint(n) {
  const out = []
  let v = n
  while (v >= 0x80) {
    out.push((v & 0x7f) | 0x80)
    v >>>= 7
  }
  out.push(v & 0x7f)
  return Buffer.from(out)
}

function leveldbLogRecord(payload) {
  const kind = Buffer.from([1]) // FULL record
  const header = Buffer.alloc(7)
  header.writeUInt32LE(crc32cMasked(Buffer.concat([kind, payload])), 0)
  header.writeUInt16LE(payload.length, 4)
  header[6] = 1
  return Buffer.concat([header, payload])
}

/**
 * Writes a minimal closed Chromium LevelDB localStorage store under
 * `<profileDir>/Partitions/ieum-diagram/Local Storage/leveldb` containing one
 * live Latin-1 entry for `genoffice-app://diagram` so Tauri's real
 * `local_storage_import.rs` imports this exact marker on startup.
 */
function seedDiagramLevelDb(profile, key, value) {
  const storeDir = join(profile, 'Partitions', 'ieum-diagram', 'Local Storage', 'leveldb')
  mkdirSync(storeDir, { recursive: true })
  // VersionEdit: tag 2 (kLogNumber) = 2
  const manifestPayload = Buffer.from([2, 2])
  writeFileSync(join(storeDir, 'MANIFEST-000001'), leveldbLogRecord(manifestPayload))
  writeFileSync(join(storeDir, 'CURRENT'), 'MANIFEST-000001\n')

  // Chromium key: "_" + storage_key + NUL + ENCODING_LATIN1 (1) + key
  const dbKey = Buffer.concat([
    Buffer.from(`_${LOCALSTORAGE_ELECTRON_ORIGIN}\0`, 'utf8'),
    Buffer.from([1]),
    Buffer.from(key, 'latin1'),
  ])
  const dbVal = Buffer.concat([Buffer.from([1]), Buffer.from(value, 'latin1')])
  const batchHeader = Buffer.alloc(12)
  batchHeader.writeBigUInt64LE(1n, 0)
  batchHeader.writeUInt32LE(1, 8)
  const batchPayload = Buffer.concat([
    batchHeader,
    Buffer.from([1]), // KIND_VALUE
    encodeVarint(dbKey.length),
    dbKey,
    encodeVarint(dbVal.length),
    dbVal,
  ])
  writeFileSync(join(storeDir, '000002.log'), leveldbLogRecord(batchPayload))
}

function sha256File(path) {
  const info = lstatSync(path)
  if (!info.isFile()) throw Error(`Expected a regular file: ${path}`)
  return createHash('sha256').update(readFileSync(path)).digest('hex')
}

function readJsonObject(path) {
  if (!existsSync(path)) return {}
  const parsed = JSON.parse(readFileSync(path, 'utf8'))
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw Error(`Expected a JSON object in ${path}`)
  }
  return parsed
}

function samePath(a, b) {
  const norm = (p) => resolve(p).replace(/[\\/]+$/, '')
  return process.platform === 'win32'
    ? norm(a).toLowerCase() === norm(b).toLowerCase()
    : norm(a) === norm(b)
}

export function seedProfile({ profileDir, projectDir, docPath }) {
  const profile = resolve(profileDir)
  const project = resolve(projectDir)
  const doc = resolve(docPath)
  const now = new Date().toISOString()
  const token = randomUUID()
  const aiKey = `sk-g6-migration-${token}`
  const chatMarker = `G6-PROJECT-CHAT-${token}`

  mkdirSync(profile, { recursive: true })
  const projectDataDir = join(project, '.seuoffice')
  const chatsDir = join(projectDataDir, 'chats')
  mkdirSync(chatsDir, { recursive: true })

  const projectFile = join(projectDataDir, 'project.json')
  writeFileSync(
    projectFile,
    `${JSON.stringify({ version: 1, id: PROJECT_ID, name: PROJECT_NAME, createdAt: now }, null, 2)}\n`,
  )
  const chatInfoFile = join(chatsDir, `${CHAT_ID}.json`)
  writeFileSync(
    chatInfoFile,
    `${JSON.stringify(
      {
        version: 1,
        id: CHAT_ID,
        projectId: PROJECT_ID,
        title: CHAT_TITLE,
        createdAt: now,
        updatedAt: now,
        origin: INSTALL_ID,
        lastEditor: 'home',
        documents: [],
      },
      null,
      2,
    )}\n`,
  )
  const chatLogFile = join(chatsDir, `${CHAT_ID}.jsonl`)
  const messages = [
    {
      id: `m1-${token}`,
      role: 'user',
      content: `Migration check ${chatMarker}`,
      createdAt: now,
      editor: 'home',
      origin: INSTALL_ID,
    },
    {
      id: `m2-${token}`,
      role: 'assistant',
      content: `Preserved ${chatMarker}`,
      createdAt: now,
      editor: 'home',
      origin: INSTALL_ID,
    },
  ]
  writeFileSync(chatLogFile, `${messages.map((m) => JSON.stringify(m)).join('\n')}\n`)

  const settingsPath = join(profile, 'app-settings.json')
  const settings = readJsonObject(settingsPath)
  const existingProjects =
    settings.projects && typeof settings.projects === 'object' && !Array.isArray(settings.projects)
      ? settings.projects
      : {}
  const list = Array.isArray(existingProjects.list)
    ? existingProjects.list.filter((entry) => entry?.id !== PROJECT_ID)
    : []
  list.unshift({ id: PROJECT_ID, path: project, pinned: false, lastUsedAt: now })
  const mergedSettings = {
    ...settings,
    theme: 'dark',
    autoUpdateCheck: true,
    projects: {
      installId: existingProjects.installId || INSTALL_ID,
      list,
      trust: {
        ...(existingProjects.trust || {}),
        [PROJECT_ID]: { decision: 'use', hashes: {} },
      },
      outsideDocuments: existingProjects.outsideDocuments || {},
      optedOutDocuments: existingProjects.optedOutDocuments || {},
      settings: {
        ...(existingProjects.settings || {}),
        [PROJECT_ID]: { memoryEnabled: true, readAgentsFiles: false },
      },
    },
  }
  writeFileSync(settingsPath, `${JSON.stringify(mergedSettings, null, 2)}\n`)

  const aiSettingsPath = join(profile, 'ai-settings.json')
  const aiSettings = readJsonObject(aiSettingsPath)
  const existingProviders =
    aiSettings.providers &&
    typeof aiSettings.providers === 'object' &&
    !Array.isArray(aiSettings.providers)
      ? aiSettings.providers
      : {}
  const mergedAiSettings = {
    ...aiSettings,
    provider: 'openai',
    providers: {
      ...existingProviders,
      openai: {
        ...(existingProviders.openai || {}),
        apiKey: aiKey,
        model: existingProviders.openai?.model || 'gpt-4o-mini',
      },
    },
  }
  writeFileSync(aiSettingsPath, `${JSON.stringify(mergedAiSettings, null, 2)}\n`)

  const recoveryDir = join(profile, 'docs-autosave', 'untitled')
  mkdirSync(recoveryDir, { recursive: true })
  const recoveryDocPath = join(recoveryDir, `${RECOVERY_ID}.docx`)
  copyFileSync(doc, recoveryDocPath)
  const recoveryMetaPath = `${recoveryDocPath}.meta.json`
  writeFileSync(
    recoveryMetaPath,
    `${JSON.stringify(
      {
        version: 1,
        kind: 'docs',
        filePath: null,
        untitledId: RECOVERY_ID,
        title: RECOVERY_TITLE,
        writtenAt: Date.now(),
        runId: 'g6-bridge-seed',
        state: 'undecided',
      },
      null,
      2,
    )}\n`,
  )

  const lsMarker = `G6-LS-${token}`
  seedDiagramLevelDb(profile, LOCALSTORAGE_MARKER_KEY, lsMarker)

  return {
    schema: 'seuoffice-g6-profile-fixture/v2',
    settings: { theme: 'dark', autoUpdateCheck: true },
    aiKey: { provider: 'openai', plain: aiKey },
    localStorage: {
      electronOrigin: LOCALSTORAGE_ELECTRON_ORIGIN,
      nativeOrigins: LOCALSTORAGE_NATIVE_ORIGINS,
      key: LOCALSTORAGE_MARKER_KEY,
      value: lsMarker,
    },
    project: {
      id: PROJECT_ID,
      name: PROJECT_NAME,
      path: project,
      chatId: CHAT_ID,
      marker: chatMarker,
      projectFileSha256: sha256File(projectFile),
      chatInfoSha256: sha256File(chatInfoFile),
      chatLogSha256: sha256File(chatLogFile),
    },
    recovery: {
      id: RECOVERY_ID,
      title: RECOVERY_TITLE,
      fileName: basename(recoveryDocPath),
      docSha256: sha256File(recoveryDocPath),
    },
  }
}

const SEALED_PREFIX = 'sealed:v1:'
const BASE64_PATTERN = /^[A-Za-z0-9+/]+={0,2}$/
const NATIVE_ORIGIN_PATTERNS = [
  /^genoffice-app-[a-z0-9-]+:\/\/localhost$/,
  /^http:\/\/genoffice-app-[a-z0-9-]+\.localhost$/,
  /^drawio-app:\/\/editor$/,
  /^http:\/\/drawio-app\.localhost$/,
]

function decodeSealedPayload(storedKey) {
  if (typeof storedKey !== 'string' || !storedKey.startsWith(SEALED_PREFIX)) return null
  const b64 = storedKey.slice(SEALED_PREFIX.length)
  if (!b64 || b64.length % 4 !== 0 || !BASE64_PATTERN.test(b64)) return null
  const raw = Buffer.from(b64, 'base64')
  // Chromium OSCrypt v10 format: "v10" + AES-128-CBC (macOS, >=19 bytes) or
  // "v10" + 12-byte nonce + ciphertext + 16-byte GCM tag (Windows, >=31 bytes).
  const isV10 = raw.length >= 19 && raw.subarray(0, 3).equals(Buffer.from('v10'))
  // Legacy Windows DPAPI blob header starts with version 1 (0x01 0x00 0x00 0x00).
  const isLegacyDpapi =
    raw.length >= 32 && raw[0] === 0x01 && raw[1] === 0x00 && raw[2] === 0x00 && raw[3] === 0x00
  return isV10 || isLegacyDpapi ? raw : null
}

export function unsealWindowsV10(storedKey, dpapiKeyHex) {
  const raw = decodeSealedPayload(storedKey)
  if (!raw || !raw.subarray(0, 3).equals(Buffer.from('v10')) || raw.length < 31) return null
  const key = Buffer.from(dpapiKeyHex, 'hex')
  if (key.length !== 32) return null
  const nonce = raw.subarray(3, 15)
  const tag = raw.subarray(raw.length - 16)
  const ciphertext = raw.subarray(15, raw.length - 16)
  const decipher = createDecipheriv('aes-256-gcm', key, nonce)
  decipher.setAuthTag(tag)
  return Buffer.concat([decipher.update(ciphertext), decipher.final()]).toString('utf8')
}

export function unsealMacosV10(storedKey, keychainPassword) {
  const raw = decodeSealedPayload(storedKey)
  if (!raw || !raw.subarray(0, 3).equals(Buffer.from('v10')) || raw.length < 19) return null
  if (typeof keychainPassword !== 'string' || keychainPassword.length === 0) return null
  const key = pbkdf2Sync(keychainPassword, 'saltysalt', 1003, 16, 'sha1')
  const iv = Buffer.from(' '.repeat(16), 'ascii')
  const ciphertext = raw.subarray(3)
  if (ciphertext.length % 16 !== 0) return null
  const decipher = createDecipheriv('aes-128-cbc', key, iv)
  return Buffer.concat([decipher.update(ciphertext), decipher.final()]).toString('utf8')
}

export function verifyProfile({
  profileDir,
  fixture,
  skipLocalStorageImport = false,
  unseal = null,
}) {
  const profile = resolve(profileDir)

  // 1. Settings + project registry
  const settingsPath = join(profile, 'app-settings.json')
  if (!existsSync(settingsPath)) throw Error('app-settings.json is missing after update')
  const settings = readJsonObject(settingsPath)
  if (
    settings.theme !== fixture.settings.theme ||
    settings.autoUpdateCheck !== fixture.settings.autoUpdateCheck
  ) {
    throw Error('app-settings.json did not preserve seeded theme/autoUpdateCheck settings')
  }
  const projectList = settings.projects?.list
  if (
    !Array.isArray(projectList) ||
    !projectList.some(
      (entry) => entry?.id === fixture.project.id && samePath(entry.path, fixture.project.path),
    )
  ) {
    throw Error('app-settings.json lost the registered G6 project entry')
  }

  // 2. Project folder and project chat files
  const projectDataDir = join(fixture.project.path, '.seuoffice')
  const projectFile = join(projectDataDir, 'project.json')
  const chatInfoFile = join(projectDataDir, 'chats', `${fixture.project.chatId}.json`)
  const chatLogFile = join(projectDataDir, 'chats', `${fixture.project.chatId}.jsonl`)
  if (sha256File(projectFile) !== fixture.project.projectFileSha256) {
    throw Error('project.json changed during migration')
  }
  if (sha256File(chatInfoFile) !== fixture.project.chatInfoSha256) {
    throw Error('project chat metadata changed during migration')
  }
  if (sha256File(chatLogFile) !== fixture.project.chatLogSha256) {
    throw Error('project chat transcript changed during migration')
  }
  if (!readFileSync(chatLogFile, 'utf8').includes(fixture.project.marker)) {
    throw Error('project chat marker is missing from transcript')
  }

  // 3. AI key (exact plain on unsealed hosts, or decrypted `sealed:v1:` matching exact seeded plaintext)
  const aiSettingsPath = join(profile, 'ai-settings.json')
  if (!existsSync(aiSettingsPath)) throw Error('ai-settings.json is missing after update')
  const ai = readJsonObject(aiSettingsPath)
  const storedKey = ai.providers?.[fixture.aiKey.provider]?.apiKey
  let keyValid = storedKey === fixture.aiKey.plain
  if (!keyValid && decodeSealedPayload(storedKey)) {
    if (typeof unseal !== 'function') {
      throw Error(
        'ai-settings.json contains a sealed:v1: AI key that cannot be verified without an unseal key',
      )
    }
    try {
      keyValid = unseal(storedKey) === fixture.aiKey.plain
    } catch {
      keyValid = false
    }
  }
  if (!keyValid) {
    throw Error('ai-settings.json lost or corrupted the seeded AI key')
  }

  // 4. Crash-recovery copy and metadata
  const recoveryDocPath = join(profile, 'docs-autosave', 'untitled', fixture.recovery.fileName)
  const recoveryMetaPath = `${recoveryDocPath}.meta.json`
  if (!existsSync(recoveryDocPath) || !existsSync(recoveryMetaPath)) {
    throw Error('crash-recovery copy or metadata is missing after update')
  }
  if (sha256File(recoveryDocPath) !== fixture.recovery.docSha256) {
    throw Error('crash-recovery copy bytes changed during migration')
  }
  const meta = readJsonObject(recoveryMetaPath)
  if (
    meta.kind !== 'docs' ||
    meta.untitledId !== fixture.recovery.id ||
    meta.title !== fixture.recovery.title ||
    !['undecided', 'later'].includes(meta.state)
  ) {
    throw Error(`unexpected crash-recovery metadata state: ${JSON.stringify(meta)}`)
  }

  // 5. Tauri localStorage import cache (must preserve the exact Electron-seeded origin and marker)
  let localStorageImport = false
  if (!skipLocalStorageImport) {
    const lsImportPath = join(profile, 'localstorage-import-v1.json')
    if (!existsSync(lsImportPath) || !lstatSync(lsImportPath).isFile()) {
      throw Error('localstorage-import-v1.json is missing after Tauri startup')
    }
    const ls = readJsonObject(lsImportPath)
    if (
      ls.version !== 1 ||
      !ls.origins ||
      typeof ls.origins !== 'object' ||
      Array.isArray(ls.origins)
    ) {
      throw Error('localstorage-import-v1.json has an invalid schema')
    }
    const expected = fixture.localStorage
    if (
      !expected ||
      !Array.isArray(expected.nativeOrigins) ||
      expected.nativeOrigins.length === 0 ||
      typeof expected.key !== 'string' ||
      !expected.key ||
      typeof expected.value !== 'string' ||
      !expected.value
    ) {
      throw Error('fixture is missing expected Electron localStorage origin/marker metadata')
    }
    const platformOrigin =
      process.platform === 'win32'
        ? expected.nativeOrigins.find((o) => o.startsWith('http://'))
        : expected.nativeOrigins.find((o) => !o.startsWith('http://'))
    const allowedOrigins = platformOrigin ? [platformOrigin] : expected.nativeOrigins
    const matchedOrigin = allowedOrigins.find(
      (origin) =>
        NATIVE_ORIGIN_PATTERNS.some((pattern) => pattern.test(origin)) &&
        ls.origins[origin] &&
        typeof ls.origins[origin] === 'object' &&
        !Array.isArray(ls.origins[origin]) &&
        ls.origins[origin][expected.key] === expected.value,
    )
    if (!matchedOrigin) {
      throw Error(
        `localstorage-import-v1.json did not preserve the seeded Electron origin/marker (${allowedOrigins.join(' or ')} -> ${expected.key})`,
      )
    }
    localStorageImport = true
  }

  return {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport,
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const [command, ...rest] = process.argv.slice(2)
  const { values } = parseArgs({
    args: rest,
    options: {
      profile: { type: 'string' },
      project: { type: 'string' },
      doc: { type: 'string' },
      out: { type: 'string' },
      fixture: { type: 'string' },
      'dpapi-key-hex': { type: 'string' },
      'macos-keychain-password': { type: 'string' },
      'skip-localstorage-import': { type: 'boolean', default: false },
    },
  })
  if (command === 'seed') {
    if (!values.profile || !values.project || !values.doc || !values.out) {
      throw Error(
        'usage: g6-profile.mjs seed --profile <dir> --project <dir> --doc <file> --out <json>',
      )
    }
    const fixture = seedProfile({
      profileDir: values.profile,
      projectDir: values.project,
      docPath: values.doc,
    })
    writeFileSync(values.out, `${JSON.stringify(fixture, null, 2)}\n`)
    console.log(JSON.stringify({ seeded: true, recoveryTitle: fixture.recovery.title }))
  } else if (command === 'verify') {
    if (!values.profile || !values.fixture) {
      throw Error(
        'usage: g6-profile.mjs verify --profile <dir> --fixture <json> [--skip-localstorage-import] [--dpapi-key-hex <hex>] [--macos-keychain-password <pw>]',
      )
    }
    const fixture = JSON.parse(readFileSync(values.fixture, 'utf8'))
    const unseal = values['dpapi-key-hex']
      ? (sealed) => unsealWindowsV10(sealed, values['dpapi-key-hex'])
      : values['macos-keychain-password']
        ? (sealed) => unsealMacosV10(sealed, values['macos-keychain-password'])
        : null
    const result = verifyProfile({
      profileDir: values.profile,
      fixture,
      skipLocalStorageImport: values['skip-localstorage-import'],
      unseal,
    })
    console.log(JSON.stringify(result))
  } else {
    throw Error('usage: g6-profile.mjs seed|verify ...')
  }
}
