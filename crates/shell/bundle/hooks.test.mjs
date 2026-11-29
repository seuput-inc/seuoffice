import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

const hooks = readFileSync(join(import.meta.dirname, 'hooks.nsh'), 'utf8')

test('hooks.nsh backs up an existing Tauri Uninstall key before replacing the install folder', () => {
  assert.match(hooks, /!define SEUOFFICE_UNINSTALL_BACKUP\b/)
  assert.match(hooks, /reg\.exe"\s+export\s+"HKCU\\\$\{SEUOFFICE_UNINSTALL_KEY\}"/)
})

test('hooks.nsh restores the previous Uninstall key on both block-start rollback and RunOnce recovery', () => {
  const failedBlock = hooks.slice(
    hooks.indexOf('seuoffice_failed:'),
    hooks.indexOf('seuoffice_started:'),
  )
  assert.match(
    failedBlock,
    /reg\.exe"\s+import\s+"\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/,
    'seuoffice_failed must restore the backed-up Tauri Uninstall key on Tauri->Tauri rollback',
  )
  assert.match(
    failedBlock,
    /Delete\s+"\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/,
    'seuoffice_failed must clean up the uninstall backup file',
  )

  const preinstall = hooks.slice(
    hooks.indexOf('!macro NSIS_HOOK_PREINSTALL'),
    hooks.indexOf('!macro SeuOfficeIcon'),
  )
  assert.match(
    preinstall,
    /reg\.exe"\s+import\s+"\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/,
    'RunOnce restore script must restore the backed-up Uninstall key after a killed install',
  )
  assert.match(
    preinstall,
    /del\s+\/f\s+\/q\s+"\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/,
    'RunOnce restore script must remove the uninstall backup file on cleanup',
  )
})

test('hooks.nsh removes the uninstall backup file after a committed install', () => {
  const afterStarted = hooks.slice(hooks.indexOf('seuoffice_started:'))
  assert.match(afterStarted, /Delete\s+"\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/)
})
