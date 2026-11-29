import assert from 'node:assert/strict'
import { createCipheriv, pbkdf2Sync, randomBytes } from 'node:crypto'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { seedProfile, unsealMacosV10, unsealWindowsV10, verifyProfile } from './g6-profile.mjs'

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), 'g6-profile-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

function sealV10AesGcm(plain, key) {
  const nonce = randomBytes(12)
  const cipher = createCipheriv('aes-256-gcm', key, nonce)
  const ciphertext = Buffer.concat([cipher.update(plain, 'utf8'), cipher.final()])
  const tag = cipher.getAuthTag()
  return `sealed:v1:${Buffer.concat([Buffer.from('v10'), nonce, ciphertext, tag]).toString('base64')}`
}

function sealV10Macos(plain, password) {
  const key = pbkdf2Sync(password, 'saltysalt', 1003, 16, 'sha1')
  const iv = Buffer.from(' '.repeat(16), 'ascii')
  const cipher = createCipheriv('aes-128-cbc', key, iv)
  const ciphertext = Buffer.concat([cipher.update(plain, 'utf8'), cipher.final()])
  return `sealed:v1:${Buffer.concat([Buffer.from('v10'), ciphertext]).toString('base64')}`
}

test('seedProfile writes Electron LevelDB marker and verifyProfile requires exact decryption and exact origin marker', (t) => {
  const root = scratch(t)
  const profile = join(root, 'profile')
  const project = join(root, 'project')
  const doc = join(root, 'sample.docx')
  writeFileSync(doc, 'synthetic-docx-bytes')

  const fixture = seedProfile({ profileDir: profile, projectDir: project, docPath: doc })

  // seedProfile must create a Chromium LevelDB store under Partitions/ieum-diagram and record the marker.
  const diagramLeveldb = join(profile, 'Partitions', 'ieum-diagram', 'Local Storage', 'leveldb')
  assert.ok(existsSync(join(diagramLeveldb, 'CURRENT')), 'expected LevelDB CURRENT file')
  assert.ok(existsSync(join(diagramLeveldb, 'MANIFEST-000001')), 'expected LevelDB MANIFEST file')
  assert.ok(existsSync(join(diagramLeveldb, '000002.log')), 'expected LevelDB .log file')
  assert.equal(fixture.localStorage?.electronOrigin, 'genoffice-app://diagram')
  assert.equal(fixture.localStorage?.key, 'g6.migration.marker')
  assert.match(fixture.localStorage?.value ?? '', /^G6-LS-/)

  // Before Tauri writes localstorage-import-v1.json, full verify fails closed,
  // while rollback verify (skipLocalStorageImport: true) succeeds.
  assert.throws(
    () => verifyProfile({ profileDir: profile, fixture }),
    /localstorage-import-v1\.json/,
  )
  const rollbackCheck = verifyProfile({
    profileDir: profile,
    fixture,
    skipLocalStorageImport: true,
  })
  assert.deepEqual(rollbackCheck, {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport: false,
  })

  // P0-5: unrelated origin entry without the seeded marker must FAIL closed.
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({
      version: 1,
      origins: { 'genoffice-app-shell://localhost': { 'seuoffice.treeState': '{"open":true}' } },
    }),
  )
  assert.throws(
    () => verifyProfile({ profileDir: profile, fixture }),
    /marker|origin/i,
    'unrelated native origin without the exact seeded marker must fail',
  )

  // Right origin with wrong marker value must FAIL closed.
  const expectedOrigin =
    process.platform === 'win32'
      ? 'http://genoffice-app-diagram.localhost'
      : 'genoffice-app-diagram://localhost'
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({
      version: 1,
      origins: { [expectedOrigin]: { [fixture.localStorage.key]: 'G6-LS-wrong-value' } },
    }),
  )
  assert.throws(
    () => verifyProfile({ profileDir: profile, fixture }),
    /marker|origin/i,
    'tampered localStorage marker value must fail',
  )

  // Exact seeded origin + key + marker passes localStorage check.
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({
      version: 1,
      origins: { [expectedOrigin]: { [fixture.localStorage.key]: fixture.localStorage.value } },
    }),
  )

  const aiPath = join(profile, 'ai-settings.json')
  const ai = JSON.parse(readFileSync(aiPath, 'utf8'))

  // P0-5: valid-looking sealed:v1: ciphertext WITHOUT decryption (no unseal callback) must FAIL closed!
  const key = randomBytes(32)
  const sealedOther = sealV10AesGcm('some-completely-different-secret', key)
  ai.providers.openai.apiKey = sealedOther
  writeFileSync(aiPath, JSON.stringify(ai, null, 2))
  assert.throws(
    () => verifyProfile({ profileDir: profile, fixture }),
    /decrypt|unseal|AI key/i,
    'sealed:v1: must NOT pass without actual decryption matching seeded plaintext',
  )

  // Decrypting another ciphertext must FAIL closed.
  assert.throws(
    () =>
      verifyProfile({
        profileDir: profile,
        fixture,
        unseal: (value) => unsealWindowsV10(value, key.toString('hex')),
      }),
    /AI key/i,
  )

  // Genuine Windows v10 AES-256-GCM ciphertext decrypting to the exact seeded plaintext PASSES.
  const sealedWin = sealV10AesGcm(fixture.aiKey.plain, key)
  ai.providers.openai.apiKey = sealedWin
  writeFileSync(aiPath, JSON.stringify(ai, null, 2))
  const verifiedWin = verifyProfile({
    profileDir: profile,
    fixture,
    unseal: (value) => unsealWindowsV10(value, key.toString('hex')),
  })
  assert.deepEqual(verifiedWin, {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport: true,
  })

  // Genuine macOS v10 AES-128-CBC ciphertext decrypting to exact seeded plaintext also PASSES.
  const sealedMac = sealV10Macos(fixture.aiKey.plain, 'peanuts')
  ai.providers.openai.apiKey = sealedMac
  writeFileSync(aiPath, JSON.stringify(ai, null, 2))
  const verifiedMac = verifyProfile({
    profileDir: profile,
    fixture,
    unseal: (value) => unsealMacosV10(value, 'peanuts'),
  })
  assert.equal(verifiedMac.aiKey, true)

  // Bogus enc: format still fails closed.
  ai.providers.openai.apiKey = 'enc:v1:bogus'
  writeFileSync(aiPath, JSON.stringify(ai, null, 2))
  assert.throws(() => verifyProfile({ profileDir: profile, fixture }), /AI key/i)
})
