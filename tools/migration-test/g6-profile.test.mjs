import assert from 'node:assert/strict'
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

  // Simulate Tauri startup: write localstorage-import-v1.json, seal AI key on Windows (enc: prefix),
  // and mark recovery copy as "later" after the user closed the launch recovery list.
  writeFileSync(
    join(profile, 'localstorage-import-v1.json'),
    JSON.stringify({ version: 1, origins: { 'genoffice-app-shell://localhost': { k: 'v' } } }),
  )
  const aiPath = join(profile, 'ai-settings.json')
  const ai = JSON.parse(readFileSync(aiPath, 'utf8'))
  ai.providers.openai.apiKey = 'enc:v1:sealed-by-dpapi'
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

  const verified = verifyProfile({ profileDir: profile, fixture })
  assert.deepEqual(verified, {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport: true,
  })

  // Tampering with project chat messages fails verification.
  writeFileSync(
    join(project, '.seuoffice', 'chats', `${fixture.project.chatId}.jsonl`),
    '{"role":"user","content":"corrupted"}\n',
  )
  assert.throws(() => verifyProfile({ profileDir: profile, fixture }), /project chat/i)
})
