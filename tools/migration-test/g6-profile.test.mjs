import assert from 'node:assert/strict'
import { createCipheriv, randomBytes } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { seedProfile, verifyProfile } from './g6-profile.mjs'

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

test('seedProfile creates settings, AI key, project chat and recovery copy, and verifyProfile catches loss or tampering', (t) => {
  const root = scratch(t)
  const profile = join(root, 'profile')
  const project = join(root, 'project')
  const doc = join(root, 'sample.docx')
  const fixturePath = join(root, 'fixture.json')
  writeFileSync(doc, 'synthetic-docx-bytes')

  const fixture = seedProfile({ profileDir: profile, projectDir: project, docPath: doc })
  writeFileSync(fixturePath, JSON.stringify(fixture, null, 2))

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

  // Empty localstorage-import-v1.json origins must fail closed.
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({ version: 1, origins: {} }),
  )
  assert.throws(() => verifyProfile({ profileDir: profile, fixture }), /non-empty|origins/i)

  // Unknown origin or empty origin entry map must also fail closed.
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({ version: 1, origins: { 'genoffice-app-shell://localhost': {} } }),
  )
  assert.throws(() => verifyProfile({ profileDir: profile, fixture }), /non-empty|origins/i)

  // Valid non-empty native origin entry passes localStorage check.
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({
      version: 1,
      origins: { 'genoffice-app-shell://localhost': { 'seuoffice.treeState': '{"open":true}' } },
    }),
  )

  // Bogus `enc:` format must be rejected; only exact plain or real `sealed:v1:` OSCrypt format passes.
  const aiPath = join(profile, 'ai-settings.json')
  const ai = JSON.parse(readFileSync(aiPath, 'utf8'))
  ai.providers.openai.apiKey = 'enc:v1:not-real-product-format'
  writeFileSync(aiPath, JSON.stringify(ai, null, 2))
  assert.throws(() => verifyProfile({ profileDir: profile, fixture }), /AI key/i)

  // Truncated/non-v10 `sealed:v1:` must also be rejected.
  ai.providers.openai.apiKey = `sealed:v1:${Buffer.from('not-v10-payload').toString('base64')}`
  writeFileSync(aiPath, JSON.stringify(ai, null, 2))
  assert.throws(() => verifyProfile({ profileDir: profile, fixture }), /AI key/i)

  // Real product `sealed:v1:` (OSCrypt v10 payload) passes, and optional unseal verifies exact plaintext.
  const key = randomBytes(32)
  const sealed = sealV10AesGcm(fixture.aiKey.plain, key)
  ai.providers.openai.apiKey = sealed
  writeFileSync(aiPath, JSON.stringify(ai, null, 2))

  const metaPath = join(
    profile,
    'docs-autosave',
    'untitled',
    `${fixture.recovery.id}.docx.meta.json`,
  )
  const meta = JSON.parse(readFileSync(metaPath, 'utf8'))
  meta.state = 'later'
  writeFileSync(metaPath, JSON.stringify(meta, null, 2))

  const verified = verifyProfile({
    profileDir: profile,
    fixture,
    unseal: (value) => {
      assert.equal(value, sealed)
      return fixture.aiKey.plain
    },
  })
  assert.deepEqual(verified, {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport: true,
  })

  // Unseal mismatch must fail closed.
  assert.throws(
    () => verifyProfile({ profileDir: profile, fixture, unseal: () => 'wrong-key' }),
    /AI key/i,
  )

  // Tampering with project chat messages fails verification.
  writeFileSync(
    join(project, '.seuoffice', 'chats', `${fixture.project.chatId}.jsonl`),
    '{"role":"user","content":"corrupted"}\n',
  )
  assert.throws(() => verifyProfile({ profileDir: profile, fixture }), /project chat/i)
})
