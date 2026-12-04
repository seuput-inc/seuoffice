// Seeds and verifies stage 3 migration §1 data (settings, platform-sealed AI key,
// project chat, crash-recovery copy, Electron real localStorage.setItem + reopen or,
// for a Tauri origin, the import cache its shell applies,
// and Tauri native webview origin storage cross-checked with localstorage-import-v1.json).
import { execFileSync } from 'node:child_process'
import {
  createCipheriv,
  createDecipheriv,
  createHash,
  pbkdf2Sync,
  randomBytes,
  randomUUID,
} from 'node:crypto'
import {
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import { createRequire } from 'node:module'
import { homedir, tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { evaluate } from './cdp.mjs'

const require = createRequire(import.meta.url)

const PROJECT_ID = 'g6-mig-proj'
const PROJECT_NAME = 'G6 Migration Project'
const CHAT_ID = 'g6-mig-chat'
const CHAT_TITLE = 'G6 Migration Chat'
const INSTALL_ID = 'g6-install'
const RECOVERY_ID = 'g6-mig-rec'
const RECOVERY_TITLE = 'G6 Migration Recovery'
const LOCALSTORAGE_ELECTRON_ORIGIN = 'file://'
const LOCALSTORAGE_NATIVE_ORIGINS = [
  'genoffice-app-shell://localhost',
  'http://genoffice-app-shell.localhost',
]
const LOCALSTORAGE_MARKER_KEY = 'g6.migration.marker'
const LOCALSTORAGE_IMPORT_FLAG_KEY = '__seuoffice_localstorage_import_v1'
const LOCALSTORAGE_IMPORT_CACHE = 'localstorage-import-v1.json'
// What the import cache holds for the marker once a Tauri origin's own store
// has it: a store rebuilt from the cache gets this, never the marker.
const LOCALSTORAGE_RELEASED_VALUE = 'G6-LS-released'
const APP_IDENTIFIER = 'com.seuput.seuoffice'

const SEALED_PREFIX = 'sealed:v1:'
const BASE64_PATTERN = /^[A-Za-z0-9+/]+={0,2}$/
const NATIVE_ORIGIN_PATTERNS = [
  /^genoffice-app-[a-z0-9-]+:\/\/localhost$/,
  /^http:\/\/genoffice-app-[a-z0-9-]+\.localhost$/,
  /^drawio-app:\/\/editor$/,
  /^http:\/\/drawio-app\.localhost$/,
]

const FORBIDDEN_ARGV_FLAGS = ['--dpapi-key-hex', '--macos-keychain-password']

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

function samePath(a, b, platform = process.platform) {
  const norm = (p) => resolve(p).replace(/[\\/]+$/, '')
  return platform === 'win32'
    ? norm(a).toLowerCase() === norm(b).toLowerCase()
    : norm(a) === norm(b)
}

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

export function sealWindowsV10(plain, dpapiKeyHex) {
  if (typeof plain !== 'string' || plain.length === 0) {
    throw Error('plain secret must be a non-empty string')
  }
  const key = Buffer.from(dpapiKeyHex ?? '', 'hex')
  if (key.length !== 32) {
    throw Error('Windows DPAPI key must be 32 bytes (64 hex characters)')
  }
  const nonce = randomBytes(12)
  const cipher = createCipheriv('aes-256-gcm', key, nonce)
  const ciphertext = Buffer.concat([cipher.update(plain, 'utf8'), cipher.final()])
  const tag = cipher.getAuthTag()
  return `${SEALED_PREFIX}${Buffer.concat([Buffer.from('v10'), nonce, ciphertext, tag]).toString('base64')}`
}

export function unsealWindowsV10(storedKey, dpapiKeyHex) {
  const raw = decodeSealedPayload(storedKey)
  if (!raw || !raw.subarray(0, 3).equals(Buffer.from('v10')) || raw.length < 31) return null
  const key = Buffer.from(dpapiKeyHex ?? '', 'hex')
  if (key.length !== 32) return null
  const nonce = raw.subarray(3, 15)
  const tag = raw.subarray(raw.length - 16)
  const ciphertext = raw.subarray(15, raw.length - 16)
  const decipher = createDecipheriv('aes-256-gcm', key, nonce)
  decipher.setAuthTag(tag)
  return Buffer.concat([decipher.update(ciphertext), decipher.final()]).toString('utf8')
}

export function sealMacosV10(plain, keychainPassword) {
  if (typeof plain !== 'string' || plain.length === 0) {
    throw Error('plain secret must be a non-empty string')
  }
  if (typeof keychainPassword !== 'string' || keychainPassword.length === 0) {
    throw Error('macOS keychain password must be a non-empty string')
  }
  const key = pbkdf2Sync(keychainPassword, 'saltysalt', 1003, 16, 'sha1')
  const iv = Buffer.from(' '.repeat(16), 'ascii')
  const cipher = createCipheriv('aes-128-cbc', key, iv)
  const ciphertext = Buffer.concat([cipher.update(plain, 'utf8'), cipher.final()])
  return `${SEALED_PREFIX}${Buffer.concat([Buffer.from('v10'), ciphertext]).toString('base64')}`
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

/**
 * Seeds a real localStorage marker through the running Electron bridge's shell
 * page (`file://`) via loopback CDP `window.localStorage.setItem`.
 */
export async function seedElectronLocalStorage({
  port,
  key = LOCALSTORAGE_MARKER_KEY,
  value = `G6-LS-${randomUUID()}`,
  evaluateFn = evaluate,
}) {
  const expr = `(() => {
    if (location.protocol !== 'file:') {
      throw new Error('unexpected Electron shell origin protocol: ' + location.protocol)
    }
    window.localStorage.setItem(${JSON.stringify(key)}, ${JSON.stringify(value)})
    return { protocol: location.protocol, value: window.localStorage.getItem(${JSON.stringify(key)}) }
  })()`
  const seen = await evaluateFn(port, 'aiOffice', expr)
  if (!seen || seen.protocol !== 'file:' || seen.value !== value) {
    throw Error(
      `Electron localStorage.setItem did not persist ${key} on file:// (got ${JSON.stringify(seen)})`,
    )
  }
  return {
    electronOrigin: LOCALSTORAGE_ELECTRON_ORIGIN,
    nativeOrigins: [...LOCALSTORAGE_NATIVE_ORIGINS],
    key,
    value,
  }
}

/**
 * Verifies after Electron bridge closes and reopens that the real Chromium
 * LevelDB store reopened cleanly and preserved the seeded localStorage marker.
 */
export async function verifyElectronLocalStorage({ port, localStorage, evaluateFn = evaluate }) {
  if (!localStorage?.key || !localStorage?.value) {
    throw Error('missing localStorage marker metadata for Electron reopen verification')
  }
  const expr = `(() => {
    if (location.protocol !== 'file:') {
      throw new Error('unexpected Electron shell origin protocol: ' + location.protocol)
    }
    return { protocol: location.protocol, value: window.localStorage.getItem(${JSON.stringify(localStorage.key)}) }
  })()`
  const seen = await evaluateFn(port, 'aiOffice', expr)
  if (!seen || seen.protocol !== 'file:' || seen.value !== localStorage.value) {
    throw Error(
      `Electron reopen did not preserve localStorage marker ${localStorage.key} on file:// (got ${JSON.stringify(seen)})`,
    )
  }
  return { verified: true, origin: LOCALSTORAGE_ELECTRON_ORIGIN, key: localStorage.key }
}

/**
 * The import cache as the shell reads it (`parse_cache` in
 * crates/shell/src/local_storage_import.rs): version 1, and every origin an
 * object of string values. The shell ignores any other cache and rebuilds it
 * from the Electron store, so the harness refuses it too.
 */
function readImportCache(cachePath) {
  const refuse = (why) => {
    throw Error(`${cachePath} is not a version 1 import cache: ${why}`)
  }
  // serde_json's as_u64 takes the integer token 1 only, not 1.0 or 1e0:
  // the raw token of each `version` field, by the object that holds it
  const versionTokens = new Map()
  let cache
  try {
    cache = JSON.parse(readFileSync(cachePath, 'utf8'), function (key, value, context) {
      if (key === 'version') versionTokens.set(this, context?.source)
      return value
    })
  } catch (err) {
    refuse(err.message)
  }
  if (!cache || typeof cache !== 'object' || Array.isArray(cache)) refuse('not an object')
  if (versionTokens.get(cache) !== '1') refuse('an unknown version')
  const { origins } = cache
  if (!origins || typeof origins !== 'object' || Array.isArray(origins)) refuse('no origins')
  for (const [origin, entries] of Object.entries(origins)) {
    if (!entries || typeof entries !== 'object' || Array.isArray(entries)) {
      refuse(`an origin that is not an object: ${origin}`)
    }
    for (const [key, value] of Object.entries(entries)) {
      if (typeof value !== 'string') refuse(`a value that is not a string: ${origin} ${key}`)
    }
  }
  return origins
}

/** Written beside the cache and renamed over it, as the shell writes it */
function writeImportCache(cachePath, origins) {
  mkdirSync(dirname(cachePath), { recursive: true })
  const temporary = `${cachePath}.tmp`
  writeFileSync(temporary, JSON.stringify({ version: 1, origins }))
  renameSync(temporary, cachePath)
}

/** The shell's native origin on `platform` among the fixture's */
function platformNativeOrigin(nativeOrigins, platform) {
  const origin =
    platform === 'win32'
      ? nativeOrigins.find((o) => o.startsWith('http://'))
      : nativeOrigins.find((o) => !o.startsWith('http://'))
  if (!origin || !NATIVE_ORIGIN_PATTERNS.some((pattern) => pattern.test(origin))) {
    throw Error(`invalid target native origin for ${platform}: ${origin}`)
  }
  return origin
}

/**
 * Seeds the localStorage marker for a Tauri origin release, which has no
 * DevTools port: the marker goes into the profile's import cache
 * (`localstorage-import-v1.json`), which the origin's shell page applies to
 * its own WKWebView/WebView2 store at its next start, together with the
 * import flag (crates/shell/src/local_storage_import.rs). The origin must not
 * be running. An existing cache (the origin's own empty import) is kept and
 * the marker added to it; one the shell would not read is an error, since the
 * origin would ignore it and rebuild it. `releaseNativeLocalStorage` then
 * takes the marker out of the cache once the origin's store holds it.
 */
export function seedNativeLocalStorage({
  profileDir,
  key = LOCALSTORAGE_MARKER_KEY,
  value = `G6-LS-${randomUUID()}`,
}) {
  const profile = resolve(profileDir)
  const cachePath = join(profile, LOCALSTORAGE_IMPORT_CACHE)
  const origins = existsSync(cachePath) ? readImportCache(cachePath) : {}
  for (const origin of LOCALSTORAGE_NATIVE_ORIGINS) {
    origins[origin] = { ...origins[origin], [key]: value }
  }
  writeImportCache(cachePath, origins)
  return {
    electronOrigin: null,
    nativeOrigins: [...LOCALSTORAGE_NATIVE_ORIGINS],
    key,
    value,
  }
}

/**
 * Once the running Tauri origin has applied the seeded marker to its own
 * store, replaces the marker in the import cache with a stand-in. From then on
 * the marker exists only in the origin's store: a candidate that reset that
 * store during the update would rebuild it from the cache with the stand-in,
 * and `verifyProfile` fails. Throws with code NATIVE_STORAGE_NOT_READY, the
 * cache untouched, while the store does not hold the marker and the flag yet.
 */
export function releaseNativeLocalStorage({
  profileDir,
  localStorage,
  platform = process.platform,
  storageDir = null,
}) {
  const cachePath = join(resolve(profileDir), LOCALSTORAGE_IMPORT_CACHE)
  const origins = readImportCache(cachePath)
  const { key, value } = localStorage
  const nativeOrigins = localStorage.nativeOrigins ?? LOCALSTORAGE_NATIVE_ORIGINS
  const origin = platformNativeOrigin(nativeOrigins, platform)
  const live = readTauriNativeOriginStorage({ platform, storageDir, origin })
  if (!live || live[LOCALSTORAGE_IMPORT_FLAG_KEY] !== '1' || live[key] !== value) {
    const engineName = platform === 'win32' ? 'WebView2' : 'WKWebView'
    const err = Error(
      `Tauri native ${engineName} origin storage for ${origin} does not hold the seeded marker ${key} and ${LOCALSTORAGE_IMPORT_FLAG_KEY} yet`,
    )
    err.code = 'NATIVE_STORAGE_NOT_READY'
    throw err
  }
  for (const native of nativeOrigins) {
    if (origins[native]?.[key] !== value) {
      throw Error(`${cachePath} does not hold the seeded marker ${key} for ${native}`)
    }
    origins[native] = { ...origins[native], [key]: LOCALSTORAGE_RELEASED_VALUE }
  }
  writeImportCache(cachePath, origins)
  return { released: true, origin, key }
}

/**
 * Whether the shell's session record (`session-record.json` in userData,
 * crates/main-core/src/shell/session_record.rs) no longer lists `doc`, so the
 * next start does not reopen it. The shell writes the record on every tab
 * change, an empty session included: a record that is missing or that the
 * shell would not read says nothing, and never counts as dropped.
 */
export function sessionDropsDoc({ profileDir, doc }) {
  const recordPath = join(resolve(profileDir), 'session-record.json')
  const leaf = doc.split(/[\\/]/).pop().toLowerCase()
  if (!existsSync(recordPath)) return { dropped: false, reason: `${recordPath} is missing` }
  let record
  try {
    record = JSON.parse(readFileSync(recordPath, 'utf8'))
  } catch (err) {
    return { dropped: false, reason: `${recordPath} cannot be read: ${err.message}` }
  }
  if (
    !record ||
    typeof record !== 'object' ||
    Array.isArray(record) ||
    record.version !== 1 ||
    // what parse_session_record requires besides the tabs
    typeof record.cleanExit !== 'boolean' ||
    typeof record.startedAt !== 'number' ||
    !Number.isFinite(record.startedAt) ||
    typeof record.restoreRun !== 'boolean' ||
    !Array.isArray(record.tabs) ||
    record.tabs.some((tab) => !tab || typeof tab !== 'object' || Array.isArray(tab))
  ) {
    return { dropped: false, reason: `${recordPath} is not a version 1 session record` }
  }
  const listed = record.tabs.some(
    (tab) =>
      typeof tab.filePath === 'string' && tab.filePath.split(/[\\/]/).pop().toLowerCase() === leaf,
  )
  return listed
    ? { dropped: false, reason: `the session record lists ${leaf}` }
    : { dropped: true, reason: `the session record does not list ${leaf}` }
}

// ---- macOS WKWebView persistent LocalStorage reader ----

function readWebKitString(buf, state) {
  if (state.offset + 4 > buf.length) return null
  const len = buf.readUInt32LE(state.offset)
  state.offset += 4
  if (len === 0) return ''
  if (state.offset + 1 > buf.length) return null
  const is8Bit = buf[state.offset]
  state.offset += 1
  if (is8Bit === 1) {
    if (state.offset + len > buf.length) return null
    const str = buf.subarray(state.offset, state.offset + len).toString('latin1')
    state.offset += len
    return str
  }
  if (is8Bit === 0) {
    const byteLen = len * 2
    if (state.offset + byteLen > buf.length) return null
    const str = buf.subarray(state.offset, state.offset + byteLen).toString('utf16le')
    state.offset += byteLen
    return str
  }
  return null
}

function readWebKitSecurityOrigin(buf, state) {
  const scheme = readWebKitString(buf, state)
  const host = readWebKitString(buf, state)
  if (scheme === null || host === null || state.offset + 1 > buf.length) return null
  const hasPort = buf[state.offset]
  state.offset += 1
  let port = null
  if (hasPort === 1) {
    if (state.offset + 2 > buf.length) return null
    port = buf.readUInt16LE(state.offset)
    state.offset += 2
  } else if (hasPort !== 0) {
    return null
  }
  return `${scheme}://${host}${port !== null ? `:${port}` : ''}`
}

export function parseWebKitOriginFile(buf) {
  const state = { offset: 0 }
  const topOrigin = readWebKitSecurityOrigin(buf, state)
  const clientOrigin = readWebKitSecurityOrigin(buf, state)
  if (!topOrigin || !clientOrigin) return null
  return { topOrigin, clientOrigin }
}

function readWebKitSqliteItems(sqlitePath) {
  const scratchDir = mkdtempSync(join(tmpdir(), 'g6-wk-ls-'))
  try {
    const dst = join(scratchDir, basename(sqlitePath))
    copyFileSync(sqlitePath, dst)
    for (const suffix of ['-wal', '-shm']) {
      const sidecar = `${sqlitePath}${suffix}`
      if (existsSync(sidecar) && lstatSync(sidecar).isFile()) {
        copyFileSync(sidecar, `${dst}${suffix}`)
      }
    }
    const entries = {}
    let usedNodeSqlite = false
    try {
      const { DatabaseSync } = require('node:sqlite')
      const db = new DatabaseSync(dst, { readOnly: true })
      try {
        const table = db
          .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'ItemTable'")
          .get()
        if (!table) return null
        const rows = db.prepare('SELECT key, value FROM ItemTable').all()
        for (const row of rows) {
          entries[String(row.key)] = Buffer.from(row.value).toString('utf16le')
        }
      } finally {
        db.close()
      }
      usedNodeSqlite = true
    } catch (err) {
      if (err?.code !== 'ERR_UNKNOWN_BUILTIN_MODULE') throw err
    }
    if (!usedNodeSqlite) {
      const tableCheck = execFileSync(
        '/usr/bin/sqlite3',
        [
          '-readonly',
          dst,
          "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'ItemTable';",
        ],
        { encoding: 'utf8' },
      ).trim()
      if (tableCheck !== 'ItemTable') return null
      const out = execFileSync(
        '/usr/bin/sqlite3',
        ['-readonly', '-json', dst, 'SELECT key, hex(value) AS valueHex FROM ItemTable;'],
        { encoding: 'utf8' },
      ).trim()
      const rows = out ? JSON.parse(out) : []
      for (const row of rows) {
        entries[String(row.key)] = Buffer.from(String(row.valueHex ?? ''), 'hex').toString(
          'utf16le',
        )
      }
    }
    return entries
  } finally {
    rmSync(scratchDir, { recursive: true, force: true })
  }
}

export function readMacosWebKitOriginStorage(webKitRoot, targetOrigin) {
  const root = webKitRoot ?? join(homedir(), 'Library', 'WebKit', APP_IDENTIFIER, 'WebsiteData')
  if (!existsSync(root)) return null

  // 1. Modern macOS 14+ WebKit WebsiteData layout: Default/<topHash>/<clientHash>/{origin, LocalStorage/localstorage.sqlite3}
  const defaultDir = join(root, 'Default')
  if (existsSync(defaultDir) && statSync(defaultDir).isDirectory()) {
    for (const topEntry of readdirSync(defaultDir, { withFileTypes: true })) {
      if (!topEntry.isDirectory()) continue
      const topPath = join(defaultDir, topEntry.name)
      for (const clientEntry of readdirSync(topPath, { withFileTypes: true })) {
        if (!clientEntry.isDirectory()) continue
        const clientPath = join(topPath, clientEntry.name)
        const originFile = join(clientPath, 'origin')
        const sqliteFile = join(clientPath, 'LocalStorage', 'localstorage.sqlite3')
        if (!existsSync(originFile) || !existsSync(sqliteFile)) continue
        const parsed = parseWebKitOriginFile(readFileSync(originFile))
        if (parsed && parsed.topOrigin === targetOrigin && parsed.clientOrigin === targetOrigin) {
          return readWebKitSqliteItems(sqliteFile)
        }
      }
    }
  }

  // 2. Legacy WebKit WebsiteData layout: LocalStorage/<scheme>_<host>_<port>.localstorage
  try {
    const parsedUrl = new URL(targetOrigin)
    const legacyName = `${parsedUrl.protocol.slice(0, -1)}_${parsedUrl.hostname}_${parsedUrl.port || '0'}.localstorage`
    const legacyPath = join(root, 'LocalStorage', legacyName)
    if (existsSync(legacyPath) && lstatSync(legacyPath).isFile()) {
      return readWebKitSqliteItems(legacyPath)
    }
  } catch {
    // ignore malformed origin
  }
  return null
}

// ---- Windows WebView2 read-only Chromium LevelDB LocalStorage reader ----

const LDB_BLOCK_SIZE = 32 * 1024
const LDB_LOG_HEADER = 7
const LDB_FOOTER_LEN = 48
const LDB_BLOCK_TRAILER = 5
const LDB_TABLE_MAGIC = 0xdb4775248b80fb57n
const SNAPPY_MAX_EXPANSION = 32

// Castagnoli CRC32C table and LevelDB masking: ((crc >> 15) | (crc << 17)) + 0xa282ead8.
const CRC32C_TABLE = (() => {
  const table = new Uint32Array(256)
  for (let i = 0; i < 256; i++) {
    let c = i
    for (let k = 0; k < 8; k++) c = c & 1 ? 0x82f63b78 ^ (c >>> 1) : c >>> 1
    table[i] = c >>> 0
  }
  return table
})()

export function crc32c(bytes) {
  let c = 0xffffffff
  for (let i = 0; i < bytes.length; i++) {
    c = CRC32C_TABLE[(c ^ bytes[i]) & 0xff] ^ (c >>> 8)
  }
  return (c ^ 0xffffffff) >>> 0
}

export function crc32cMasked(bytes) {
  const crc = crc32c(bytes)
  return ((((crc >>> 15) | (crc << 17)) >>> 0) + 0xa282ead8) >>> 0
}

function readVarint(buf, state) {
  let value = 0n
  let shift = 0n
  while (state.offset < buf.length) {
    const byte = buf[state.offset++]
    if (shift >= 64n) return null
    value |= BigInt(byte & 0x7f) << shift
    if ((byte & 0x80) === 0) return value
    shift += 7n
  }
  return null
}

function readPrefixed(buf, state) {
  const len = readVarint(buf, state)
  if (len === null || len > BigInt(buf.length - state.offset)) return null
  const n = Number(len)
  const slice = buf.subarray(state.offset, state.offset + n)
  state.offset += n
  return slice
}

function readLogRecords(data) {
  const records = []
  let pending = null
  let at = 0
  while (at < data.length) {
    const room = LDB_BLOCK_SIZE - (at % LDB_BLOCK_SIZE)
    if (room < LDB_LOG_HEADER) {
      at += room
      continue
    }
    if (at + LDB_LOG_HEADER > data.length) break
    const storedCrc = data.readUInt32LE(at)
    const length = data.readUInt16LE(at + 4)
    const kind = data[at + 6]
    const start = at + LDB_LOG_HEADER
    if (kind === 0 && length === 0) {
      if (storedCrc !== 0) {
        throw Error(
          `corrupt LevelDB log zero-padding header: non-zero CRC32C 0x${storedCrc.toString(16)}`,
        )
      }
      at += room
      continue
    }
    if (length > room - LDB_LOG_HEADER) throw Error('corrupt LevelDB log record crossing block')
    if (start + length > data.length) break
    const actualCrc = crc32cMasked(data.subarray(at + 6, start + length))
    if (storedCrc !== actualCrc) {
      throw Error(
        `corrupt LevelDB log record: CRC32C mismatch (stored 0x${storedCrc.toString(16)}, expected 0x${actualCrc.toString(16)})`,
      )
    }
    const frag = data.subarray(start, start + length)
    if (kind === 1 && !pending) {
      records.push(Buffer.from(frag))
    } else if (kind === 2 && !pending) {
      pending = [Buffer.from(frag)]
    } else if (kind === 3 && pending) {
      pending.push(Buffer.from(frag))
    } else if (kind === 4 && pending) {
      pending.push(Buffer.from(frag))
      records.push(Buffer.concat(pending))
      pending = null
    } else {
      throw Error('LevelDB log record out of sequence')
    }
    at = start + length
  }
  return records
}

function parseManifestVersion(manifestBytes) {
  const tables = new Set()
  let logNumber = 0n
  let prevLogNumber = 0n
  for (const record of readLogRecords(manifestBytes)) {
    const state = { offset: 0 }
    while (state.offset < record.length) {
      const tag = Number(readVarint(record, state))
      if (tag === 1) {
        if (!readPrefixed(record, state)) throw Error('malformed manifest comparator')
      } else if (tag === 2) {
        const v = readVarint(record, state)
        if (v === null) throw Error('malformed manifest logNumber')
        logNumber = v
      } else if (tag === 3 || tag === 4) {
        if (readVarint(record, state) === null) throw Error('malformed manifest metadata')
      } else if (tag === 5) {
        if (readVarint(record, state) === null || !readPrefixed(record, state)) {
          throw Error('malformed manifest compact pointer')
        }
      } else if (tag === 6) {
        if (readVarint(record, state) === null) throw Error('malformed manifest deleted file')
        const num = readVarint(record, state)
        if (num === null) throw Error('malformed manifest deleted file number')
        tables.delete(num)
      } else if (tag === 7) {
        if (readVarint(record, state) === null) throw Error('malformed manifest new file')
        const num = readVarint(record, state)
        if (
          num === null ||
          readVarint(record, state) === null ||
          !readPrefixed(record, state) ||
          !readPrefixed(record, state)
        ) {
          throw Error('malformed manifest new file entry')
        }
        tables.add(num)
      } else if (tag === 9) {
        const v = readVarint(record, state)
        if (v === null) throw Error('malformed manifest prevLogNumber')
        prevLogNumber = v
      } else {
        throw Error(`unknown LevelDB manifest tag ${tag}`)
      }
    }
  }
  return { tables, logNumber, prevLogNumber }
}

function snappyDecompress(input) {
  const state = { offset: 0 }
  const expectedBig = readVarint(input, state)
  if (expectedBig === null) return null
  const expected = Number(expectedBig)
  if (expected > input.length * SNAPPY_MAX_EXPANSION) return null
  const out = Buffer.alloc(expected)
  let outPos = 0
  while (state.offset < input.length) {
    const tag = input[state.offset++]
    const type = tag & 3
    if (type === 0) {
      let len = tag >>> 2
      if (len >= 60) {
        const extra = len - 59
        if (state.offset + extra > input.length) return null
        len = 0
        for (let i = 0; i < extra; i++) len |= input[state.offset + i] << (8 * i)
        state.offset += extra
      }
      len += 1
      if (state.offset + len > input.length || outPos + len > expected) return null
      input.copy(out, outPos, state.offset, state.offset + len)
      state.offset += len
      outPos += len
      continue
    }
    let len
    let offset
    if (type === 1) {
      if (state.offset >= input.length) return null
      len = 4 + ((tag >>> 2) & 7)
      offset = ((tag >>> 5) << 8) | input[state.offset++]
    } else if (type === 2) {
      if (state.offset + 2 > input.length) return null
      len = 1 + (tag >>> 2)
      offset = input.readUInt16LE(state.offset)
      state.offset += 2
    } else {
      if (state.offset + 4 > input.length) return null
      len = 1 + (tag >>> 2)
      offset = input.readUInt32LE(state.offset)
      state.offset += 4
    }
    if (offset === 0 || offset > outPos || outPos + len > expected) return null
    for (let i = 0; i < len; i++) {
      out[outPos] = out[outPos - offset]
      outPos += 1
    }
  }
  return outPos === expected ? out : null
}

function readBlockHandle(buf, state) {
  const offset = readVarint(buf, state)
  const size = readVarint(buf, state)
  if (offset === null || size === null) return null
  return { offset: Number(offset), size: Number(size) }
}

function readTableBlock(data, handle) {
  const end = handle.offset + handle.size
  if (end + LDB_BLOCK_TRAILER > data.length) throw Error('LevelDB table block out of range')
  const storedCrc = data.readUInt32LE(end + 1)
  const actualCrc = crc32cMasked(data.subarray(handle.offset, end + 1))
  if (storedCrc !== actualCrc) {
    throw Error(
      `corrupt LevelDB table block: CRC32C mismatch (stored 0x${storedCrc.toString(16)}, expected 0x${actualCrc.toString(16)})`,
    )
  }
  const raw = data.subarray(handle.offset, end)
  const compression = data[end]
  if (compression === 0) return raw
  if (compression === 1) {
    const decoded = snappyDecompress(raw)
    if (!decoded) throw Error('corrupt Snappy block in LevelDB table')
    return decoded
  }
  throw Error(`unsupported LevelDB block compression ${compression}`)
}

function forEachTableBlockEntry(block, visit) {
  if (block.length < 4) throw Error('malformed LevelDB block')
  const restarts = block.readUInt32LE(block.length - 4)
  const tail = restarts * 4 + 4
  if (tail > block.length) throw Error('malformed LevelDB block restart array')
  const entries = block.subarray(0, block.length - tail)
  const state = { offset: 0 }
  let key = Buffer.alloc(0)
  while (state.offset < entries.length) {
    const shared = Number(readVarint(entries, state))
    const added = Number(readVarint(entries, state))
    const valLen = Number(readVarint(entries, state))
    if (shared > key.length || state.offset + added + valLen > entries.length) {
      throw Error('malformed LevelDB block entry')
    }
    const delta = entries.subarray(state.offset, state.offset + added)
    const value = entries.subarray(state.offset + added, state.offset + added + valLen)
    key = Buffer.concat([key.subarray(0, shared), delta])
    visit(key, value)
    state.offset += added + valLen
  }
}

function offerEntry(newest, keyBuf, seq, valueBuf) {
  const hexKey = keyBuf.toString('hex')
  const existing = newest.get(hexKey)
  if (!existing || existing.seq < seq) {
    newest.set(hexKey, {
      key: Buffer.from(keyBuf),
      seq,
      value: valueBuf ? Buffer.from(valueBuf) : null,
    })
  }
}

function readTableEntries(tableBytes, newest) {
  if (tableBytes.length < LDB_FOOTER_LEN) throw Error('malformed LevelDB table')
  const footer = tableBytes.subarray(tableBytes.length - LDB_FOOTER_LEN)
  if (footer.readBigUInt64LE(LDB_FOOTER_LEN - 8) !== LDB_TABLE_MAGIC) {
    throw Error('invalid LevelDB table magic')
  }
  const fState = { offset: 0 }
  const metaindex = readBlockHandle(footer, fState)
  const index = readBlockHandle(footer, fState)
  if (!metaindex || !index) throw Error('malformed LevelDB footer handles')
  const metaindexBlock = readTableBlock(tableBytes, metaindex)
  forEachTableBlockEntry(metaindexBlock, (_metaName, handleBytes) => {
    const mState = { offset: 0 }
    const metaHandle = readBlockHandle(handleBytes, mState)
    if (!metaHandle) throw Error('malformed LevelDB metaindex entry')
    readTableBlock(tableBytes, metaHandle)
  })
  const indexBlock = readTableBlock(tableBytes, index)
  forEachTableBlockEntry(indexBlock, (_k, handleBytes) => {
    const hState = { offset: 0 }
    const handle = readBlockHandle(handleBytes, hState)
    if (!handle) throw Error('malformed LevelDB index entry')
    const dataBlock = readTableBlock(tableBytes, handle)
    forEachTableBlockEntry(dataBlock, (internalKey, value) => {
      if (internalKey.length < 8) throw Error('malformed LevelDB internal key')
      const userKey = internalKey.subarray(0, internalKey.length - 8)
      const tag = internalKey.readBigUInt64LE(internalKey.length - 8)
      const seq = tag >> 8n
      const kind = Number(tag & 0xffn)
      if (kind === 1) offerEntry(newest, userKey, seq, value)
      else if (kind === 0) offerEntry(newest, userKey, seq, null)
    })
  })
}

function readLogEntries(logBytes, newest) {
  for (const record of readLogRecords(logBytes)) {
    if (record.length < 12) continue
    const baseSeq = record.readBigUInt64LE(0)
    const count = record.readUInt32LE(8)
    const state = { offset: 12 }
    for (let i = 0; i < count; i++) {
      if (state.offset >= record.length) break
      const tag = record[state.offset++]
      const key = readPrefixed(record, state)
      if (!key) break
      const seq = baseSeq + BigInt(i)
      if (tag === 1) {
        const val = readPrefixed(record, state)
        if (!val) break
        offerEntry(newest, key, seq, val)
      } else if (tag === 0) {
        offerEntry(newest, key, seq, null)
      } else {
        break
      }
    }
  }
}

function decodeChromiumString(buf) {
  if (!buf || buf.length === 0) return null
  const enc = buf[0]
  const body = buf.subarray(1)
  if (enc === 1) return body.toString('latin1')
  if (enc === 0) {
    if (body.length % 2 !== 0) return null
    return body.toString('utf16le')
  }
  return null
}

function isLevelDbStoreFile(name) {
  return (
    name === 'CURRENT' ||
    name.startsWith('MANIFEST-') ||
    name.endsWith('.log') ||
    name.endsWith('.ldb') ||
    name.endsWith('.sst')
  )
}

function readLevelDbLiveEntries(leveldbDir) {
  const scratchDir = mkdtempSync(join(tmpdir(), 'g6-wv2-ls-'))
  try {
    for (const entry of readdirSync(leveldbDir, { withFileTypes: true })) {
      if (entry.isFile() && isLevelDbStoreFile(entry.name)) {
        copyFileSync(join(leveldbDir, entry.name), join(scratchDir, entry.name))
      }
    }
    const currentPath = join(scratchDir, 'CURRENT')
    if (!existsSync(currentPath)) return null
    const manifestName = readFileSync(currentPath, 'utf8').trim()
    if (!manifestName || manifestName.includes('/') || manifestName.includes('\\')) return null
    const manifestPath = join(scratchDir, manifestName)
    if (!existsSync(manifestPath)) return null
    const version = parseManifestVersion(readFileSync(manifestPath))
    const newest = new Map()
    for (const tableNum of version.tables) {
      const padded = String(tableNum).padStart(6, '0')
      const ldb = join(scratchDir, `${padded}.ldb`)
      const sst = join(scratchDir, `${padded}.sst`)
      const file = existsSync(ldb) ? ldb : existsSync(sst) ? sst : null
      if (!file) throw Error(`missing LevelDB table ${padded}`)
      readTableEntries(readFileSync(file), newest)
    }
    const logs = readdirSync(scratchDir)
      .filter((name) => /^\d+\.log$/.test(name))
      .map((name) => ({ num: BigInt(name.slice(0, -4)), name }))
      .sort((a, b) => (a.num < b.num ? -1 : a.num > b.num ? 1 : 0))
    for (const { num, name } of logs) {
      if (num < version.logNumber && num !== version.prevLogNumber) continue
      readLogEntries(readFileSync(join(scratchDir, name)), newest)
    }
    const live = []
    for (const { key, value } of newest.values()) {
      if (value !== null) live.push([key, value])
    }
    return live
  } finally {
    rmSync(scratchDir, { recursive: true, force: true })
  }
}

export function readWindowsWebView2OriginStorage(storageRoot, targetOrigin) {
  const candidates = []
  if (storageRoot) {
    candidates.push(
      storageRoot,
      join(storageRoot, 'Default', 'Local Storage', 'leveldb'),
      join(storageRoot, 'EBWebView', 'Default', 'Local Storage', 'leveldb'),
    )
  } else {
    const localAppData = process.env.LOCALAPPDATA
    const appData = process.env.APPDATA
    if (localAppData) {
      candidates.push(
        join(localAppData, APP_IDENTIFIER, 'EBWebView', 'Default', 'Local Storage', 'leveldb'),
        join(localAppData, 'SeuOffice', 'EBWebView', 'Default', 'Local Storage', 'leveldb'),
      )
    }
    if (appData) {
      candidates.push(
        join(appData, APP_IDENTIFIER, 'EBWebView', 'Default', 'Local Storage', 'leveldb'),
      )
    }
  }
  const leveldbDir = candidates.find((dir) => existsSync(join(dir, 'CURRENT')))
  if (!leveldbDir) return null
  const live = readLevelDbLiveEntries(leveldbDir)
  if (!live) return null
  const normalizedTarget = targetOrigin.replace(/\/$/, '')
  const entries = {}
  let foundAny = false
  for (const [dbKey, dbVal] of live) {
    if (dbKey.length < 3 || dbKey[0] !== 0x5f) continue // must start with '_'
    const nul = dbKey.indexOf(0, 1)
    if (nul < 0) continue
    const storageKey = dbKey.subarray(1, nul).toString('utf8')
    if (storageKey.includes('^')) continue // first-party origin only
    if (storageKey.replace(/\/$/, '') !== normalizedTarget) continue
    const key = decodeChromiumString(dbKey.subarray(nul + 1))
    const val = decodeChromiumString(dbVal)
    if (key === null || val === null) continue
    entries[key] = val
    foundAny = true
  }
  return foundAny ? entries : null
}

export function readTauriNativeOriginStorage({
  platform = process.platform,
  storageDir = null,
  origin,
}) {
  if (platform === 'win32') {
    return readWindowsWebView2OriginStorage(storageDir, origin)
  }
  return readMacosWebKitOriginStorage(storageDir, origin)
}

export function seedProfile({ profileDir, projectDir, docPath, seal, localStorage = null }) {
  if (typeof seal !== 'function') {
    throw Error(
      'seedProfile requires a platform seal function so AI keys are never stored in plaintext',
    )
  }
  const profile = resolve(profileDir)
  const project = resolve(projectDir)
  const doc = resolve(docPath)
  const now = new Date().toISOString()
  const token = randomUUID()
  const aiKey = `sk-g6-migration-${token}`
  const sealedAiKey = seal(aiKey)
  if (!decodeSealedPayload(sealedAiKey)) {
    throw Error('platform seal function must return a valid sealed:v1: payload')
  }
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
        apiKey: sealedAiKey,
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

  const lsSpec =
    localStorage && typeof localStorage === 'object'
      ? {
          electronOrigin:
            localStorage.electronOrigin === undefined
              ? LOCALSTORAGE_ELECTRON_ORIGIN
              : localStorage.electronOrigin,
          nativeOrigins: Array.isArray(localStorage.nativeOrigins)
            ? localStorage.nativeOrigins
            : [...LOCALSTORAGE_NATIVE_ORIGINS],
          key: localStorage.key,
          value: localStorage.value,
        }
      : {
          electronOrigin: LOCALSTORAGE_ELECTRON_ORIGIN,
          nativeOrigins: [...LOCALSTORAGE_NATIVE_ORIGINS],
          key: LOCALSTORAGE_MARKER_KEY,
          value: `G6-LS-${token}`,
        }

  return {
    schema: 'seuoffice-g6-profile-fixture/v3',
    settings: { theme: 'dark', autoUpdateCheck: true },
    aiKey: { provider: 'openai', plain: aiKey },
    localStorage: lsSpec,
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

export function verifyProfile({
  profileDir,
  fixture,
  skipLocalStorageImport = false,
  unseal = null,
  tauriStorageDir = null,
  platform = process.platform,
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
      (entry) =>
        entry?.id === fixture.project.id && samePath(entry.path, fixture.project.path, platform),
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

  // 3. AI key (plaintext is strictly forbidden; must be sealed:v1: decrypted to exact seeded plaintext)
  const aiSettingsPath = join(profile, 'ai-settings.json')
  if (!existsSync(aiSettingsPath)) throw Error('ai-settings.json is missing after update')
  const ai = readJsonObject(aiSettingsPath)
  const storedKey = ai.providers?.[fixture.aiKey.provider]?.apiKey
  if (!decodeSealedPayload(storedKey)) {
    throw Error('ai-settings.json must store a sealed:v1: AI key (plaintext is forbidden)')
  }
  if (typeof unseal !== 'function') {
    throw Error(
      'ai-settings.json contains a sealed:v1: AI key that cannot be verified without an unseal key',
    )
  }
  let decrypted
  try {
    decrypted = unseal(storedKey)
  } catch {
    decrypted = null
  }
  if (decrypted !== fixture.aiKey.plain) {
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

  // 5. Tauri localStorage: cross-check import cache AND real native webview origin storage
  let localStorageImport = false
  if (!skipLocalStorageImport) {
    const lsImportPath = join(profile, LOCALSTORAGE_IMPORT_CACHE)
    if (!existsSync(lsImportPath) || !lstatSync(lsImportPath).isFile()) {
      throw Error('localstorage-import-v1.json is missing after Tauri startup')
    }
    const origins = readImportCache(lsImportPath)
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
    const platformOrigin = platformNativeOrigin(expected.nativeOrigins, platform)
    const cached = origins[platformOrigin]?.[expected.key]
    if (expected.electronOrigin === null) {
      // A Tauri origin: its own store holds the marker, which
      // releaseNativeLocalStorage took out of the cache before the update.
      if (cached === expected.value) {
        throw Error(
          `the import cache still holds the marker for ${platformOrigin}: a reset store would be rebuilt from it, so the origin's own store is not what is checked`,
        )
      }
      if (cached !== LOCALSTORAGE_RELEASED_VALUE) {
        throw Error(
          `localstorage-import-v1.json lost the released marker ${expected.key} for ${platformOrigin}`,
        )
      }
    } else if (cached !== expected.value) {
      throw Error(
        `localstorage-import-v1.json did not preserve the seeded Electron origin/marker (${platformOrigin} -> ${expected.key})`,
      )
    }

    const nativeEntries = readTauriNativeOriginStorage({
      platform,
      storageDir: tauriStorageDir,
      origin: platformOrigin,
    })
    const engineName = platform === 'win32' ? 'WebView2' : 'WKWebView'
    if (!nativeEntries) {
      const err = Error(
        `Tauri native ${engineName} origin storage is missing for ${platformOrigin}`,
      )
      err.code = 'NATIVE_STORAGE_NOT_READY'
      throw err
    }
    if (nativeEntries[LOCALSTORAGE_IMPORT_FLAG_KEY] !== '1') {
      const err = Error(
        `Tauri native ${engineName} origin storage for ${platformOrigin} is missing ${LOCALSTORAGE_IMPORT_FLAG_KEY}='1'`,
      )
      err.code = 'NATIVE_STORAGE_NOT_READY'
      throw err
    }
    if (nativeEntries[expected.key] === LOCALSTORAGE_RELEASED_VALUE) {
      throw Error(
        `Tauri native ${engineName} origin storage for ${platformOrigin} was reset during the update and rebuilt from the import cache: it holds the released stand-in, not the marker`,
      )
    }
    if (nativeEntries[expected.key] !== expected.value) {
      throw Error(
        `Tauri native ${engineName} origin storage for ${platformOrigin} did not preserve seeded marker ${expected.key}`,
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

function readSecretFromStdin() {
  const raw = readFileSync(0, 'utf8').replace(/\r?\n$/, '')
  if (!raw) throw Error('expected non-empty secret on stdin')
  return raw
}

export function readSecretFromFile(secretPath, platform = process.platform) {
  if (process.platform === 'win32' || platform === 'win32') {
    throw Error(
      'Refusing secret file input on Windows; pass secrets exclusively via stdin (--dpapi-key-stdin)',
    )
  }
  const full = resolve(secretPath)
  const st = lstatSync(full)
  if (!st.isFile()) throw Error(`secret path must be a regular file: ${full}`)
  if ((st.mode & 0o077) !== 0) {
    throw Error(`secret file must have 0600 permissions (no group/other access): ${full}`)
  }
  const raw = readFileSync(full, 'utf8').replace(/\r?\n$/, '')
  if (!raw) throw Error(`secret file is empty: ${full}`)
  return raw
}

function resolveSecretCallbacks(values) {
  const platform = values.platform ?? process.platform
  const modes = [
    values['dpapi-key-stdin'] ? 'dpapi-stdin' : null,
    values['dpapi-key-file'] ? 'dpapi-file' : null,
    values['macos-keychain-password-stdin'] ? 'mac-stdin' : null,
    values['macos-keychain-password-file'] ? 'mac-file' : null,
  ].filter(Boolean)
  if (modes.length > 1) {
    throw Error('specify exactly one secret input source (stdin or 0600 file)')
  }
  if (modes.length === 0) return { seal: null, unseal: null }
  const mode = modes[0]
  if (mode === 'dpapi-stdin' || mode === 'dpapi-file') {
    const hex =
      mode === 'dpapi-stdin'
        ? readSecretFromStdin()
        : readSecretFromFile(values['dpapi-key-file'], platform)
    return {
      seal: (plain) => sealWindowsV10(plain, hex),
      unseal: (sealed) => unsealWindowsV10(sealed, hex),
    }
  }
  const pw =
    mode === 'mac-stdin'
      ? readSecretFromStdin()
      : readSecretFromFile(values['macos-keychain-password-file'], platform)
  return {
    seal: (plain) => sealMacosV10(plain, pw),
    unseal: (sealed) => unsealMacosV10(sealed, pw),
  }
}

/** Runs `attempt` again every 500 ms while it throws NATIVE_STORAGE_NOT_READY, until `waitSeconds` pass */
async function whileStorageNotReady(waitSeconds, attempt) {
  const deadline = Date.now() + Math.max(0, waitSeconds) * 1000
  while (true) {
    try {
      return attempt()
    } catch (err) {
      if (err?.code === 'NATIVE_STORAGE_NOT_READY' && Date.now() < deadline) {
        await new Promise((r) => setTimeout(r, 500))
        continue
      }
      throw err
    }
  }
}

async function main() {
  const [command, ...rest] = process.argv.slice(2)
  for (const arg of rest) {
    const flag = arg.split('=')[0]
    if (FORBIDDEN_ARGV_FLAGS.includes(flag)) {
      throw Error(
        `Refusing to accept secrets on CLI argv (${flag}); pass via --dpapi-key-stdin/--dpapi-key-file or --macos-keychain-password-stdin/--macos-keychain-password-file`,
      )
    }
  }
  const { values } = parseArgs({
    args: rest,
    options: {
      profile: { type: 'string' },
      project: { type: 'string' },
      doc: { type: 'string' },
      out: { type: 'string' },
      fixture: { type: 'string' },
      port: { type: 'string' },
      'ls-file': { type: 'string' },
      'tauri-storage-dir': { type: 'string' },
      platform: { type: 'string' },
      'wait-storage-seconds': { type: 'string', default: '0' },
      'dpapi-key-stdin': { type: 'boolean', default: false },
      'dpapi-key-file': { type: 'string' },
      'macos-keychain-password-stdin': { type: 'boolean', default: false },
      'macos-keychain-password-file': { type: 'string' },
      'skip-localstorage-import': { type: 'boolean', default: false },
    },
  })

  if (command === 'seed-ls') {
    if (!values.port || !values.out) {
      throw Error('usage: g6-profile.mjs seed-ls --port <port> --out <json>')
    }
    const lsSpec = await seedElectronLocalStorage({ port: Number(values.port) })
    writeFileSync(values.out, `${JSON.stringify(lsSpec, null, 2)}\n`)
    console.log(JSON.stringify({ seededLocalStorage: true, key: lsSpec.key }))
  } else if (command === 'seed-native-ls') {
    if (!values.profile || !values.out) {
      throw Error('usage: g6-profile.mjs seed-native-ls --profile <dir> --out <json>')
    }
    const lsSpec = seedNativeLocalStorage({ profileDir: values.profile })
    writeFileSync(values.out, `${JSON.stringify(lsSpec, null, 2)}\n`)
    console.log(JSON.stringify({ seededLocalStorage: true, key: lsSpec.key }))
  } else if (command === 'release-native-ls') {
    if (!values.profile || !values['ls-file']) {
      throw Error(
        'usage: g6-profile.mjs release-native-ls --profile <dir> --ls-file <json> [--platform <p>] [--tauri-storage-dir <dir>] [--wait-storage-seconds <n>]',
      )
    }
    const lsSpec = readJsonObject(values['ls-file'])
    const res = await whileStorageNotReady(Number(values['wait-storage-seconds'] ?? 0), () =>
      releaseNativeLocalStorage({
        profileDir: values.profile,
        localStorage: lsSpec,
        platform: values.platform ?? process.platform,
        storageDir: values['tauri-storage-dir'] ?? null,
      }),
    )
    console.log(JSON.stringify(res))
  } else if (command === 'session-drops') {
    if (!values.profile || !values.doc) {
      throw Error('usage: g6-profile.mjs session-drops --profile <dir> --doc <file>')
    }
    const res = sessionDropsDoc({ profileDir: values.profile, doc: values.doc })
    if (!res.dropped) {
      console.error(res.reason)
      process.exitCode = 1
    }
  } else if (command === 'verify-ls') {
    if (!values.port || !values['ls-file']) {
      throw Error('usage: g6-profile.mjs verify-ls --port <port> --ls-file <json>')
    }
    const lsSpec = readJsonObject(values['ls-file'])
    const res = await verifyElectronLocalStorage({
      port: Number(values.port),
      localStorage: lsSpec,
    })
    console.log(JSON.stringify(res))
  } else if (command === 'seed') {
    if (!values.profile || !values.project || !values.doc || !values.out) {
      throw Error(
        'usage: g6-profile.mjs seed --profile <dir> --project <dir> --doc <file> --out <json> [--ls-file <json>] (--dpapi-key-stdin|--dpapi-key-file <f>|--macos-keychain-password-stdin|--macos-keychain-password-file <f>)',
      )
    }
    const { seal } = resolveSecretCallbacks(values)
    const lsSpec = values['ls-file'] ? readJsonObject(values['ls-file']) : null
    const fixture = seedProfile({
      profileDir: values.profile,
      projectDir: values.project,
      docPath: values.doc,
      seal,
      localStorage: lsSpec,
    })
    writeFileSync(values.out, `${JSON.stringify(fixture, null, 2)}\n`)
    console.log(JSON.stringify({ seeded: true, recoveryTitle: fixture.recovery.title }))
  } else if (command === 'verify') {
    if (!values.profile || !values.fixture) {
      throw Error(
        'usage: g6-profile.mjs verify --profile <dir> --fixture <json> [--skip-localstorage-import] [--tauri-storage-dir <dir>] [--wait-storage-seconds <n>] (--dpapi-key-stdin|--dpapi-key-file <f>|--macos-keychain-password-stdin|--macos-keychain-password-file <f>)',
      )
    }
    const fixture = JSON.parse(readFileSync(values.fixture, 'utf8'))
    const { unseal } = resolveSecretCallbacks(values)
    const result = await whileStorageNotReady(Number(values['wait-storage-seconds'] ?? 0), () =>
      verifyProfile({
        profileDir: values.profile,
        fixture,
        skipLocalStorageImport: values['skip-localstorage-import'],
        unseal,
        tauriStorageDir: values['tauri-storage-dir'] ?? null,
        platform: values.platform ?? process.platform,
      }),
    )
    console.log(JSON.stringify(result))
  } else {
    throw Error(
      'usage: g6-profile.mjs seed-ls|seed-native-ls|release-native-ls|session-drops|verify-ls|seed|verify ...',
    )
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  await main()
}
