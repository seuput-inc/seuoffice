import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

const hooks = readFileSync(join(import.meta.dirname, 'hooks.nsh'), 'utf8')

test('hooks.nsh preserves unrecovered .previous and uninstall backups on installer retry', () => {
  const preinstall = hooks.slice(
    hooks.indexOf('!macro NSIS_HOOK_PREINSTALL'),
    hooks.indexOf('!macro SeuOfficeIcon'),
  )
  // Must guard against unrecovered .reg.pending / .reg AND .previous BEFORE touching any backup.
  const pendingGuard = preinstall.search(
    /\$\{If\} \$\{FileExists\} "\$\{SEUOFFICE_UNINSTALL_PENDING\}"[\s\S]*?\$\{OrIf\} \$\{FileExists\} "\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/,
  )
  assert.notEqual(
    pendingGuard,
    -1,
    'NSIS_HOOK_PREINSTALL must fail closed if SEUOFFICE_UNINSTALL_PENDING or SEUOFFICE_UNINSTALL_BACKUP still exists',
  )
  const unrecoveredGuard = preinstall.search(
    /\$\{If\} \$\{FileExists\} "\$INSTDIR\.previous\\\$\{MAINBINARYNAME\}\.exe"[\s\S]*?\$\{AndIfNot\} \$\{FileExists\} "\$INSTDIR\\\$\{SEUOFFICE_COMPLETE_MARK\}"/,
  )
  assert.notEqual(
    unrecoveredGuard,
    -1,
    'NSIS_HOOK_PREINSTALL must detect unrecovered .previous before deleting backups',
  )
  const firstDeleteBackup = preinstall.indexOf('Delete "${SEUOFFICE_UNINSTALL_BACKUP}"')
  const firstRmPrevious = preinstall.indexOf('RMDir /r "$INSTDIR.previous"')
  assert.ok(
    pendingGuard < firstRmPrevious && unrecoveredGuard < firstRmPrevious,
    'unrecovered guards must execute before removing $INSTDIR.previous',
  )
  assert.ok(
    firstDeleteBackup === -1 || pendingGuard < firstDeleteBackup,
    'NSIS_HOOK_PREINSTALL must never delete a pre-existing SEUOFFICE_UNINSTALL_BACKUP before guarding',
  )
  // Must not unconditionally delete SEUOFFICE_UNINSTALL_BACKUP before the Rename/export block.
  const beforeInstallCheck = preinstall.slice(
    0,
    preinstall.indexOf('${If} ${FileExists} "$INSTDIR\\${MAINBINARYNAME}.exe"'),
  )
  assert.doesNotMatch(
    beforeInstallCheck,
    /Delete "\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/,
    'NSIS_HOOK_PREINSTALL must not delete leftover .reg backups before checking existing install',
  )
  assert.match(hooks, /!define SEUOFFICE_UNINSTALL_PENDING\b/)
  assert.match(hooks, /!define SEUOFFICE_ATTEMPT_PREFIX\b/)
  assert.match(hooks, /reg\.exe"\s+export\s+"HKCU\\\$\{SEUOFFICE_UNINSTALL_KEY\}"/)
})

function extractRestoreBatchLines() {
  const preinstall = hooks.slice(
    hooks.indexOf('!macro NSIS_HOOK_PREINSTALL'),
    hooks.indexOf('!macro SeuOfficeIcon'),
  )
  const lines = []
  for (const match of preinstall.matchAll(/FileWrite \$6 '([^']*)\$\\r\$\\n'/g)) {
    lines.push(match[1])
  }
  return lines
}

function simulateRestoreBatch(lines, state, { regImportExit = 0 } = {}) {
  const labels = new Map()
  lines.forEach((line, idx) => {
    const trimmed = line.trim()
    if (trimmed.startsWith(':')) labels.set(trimmed.slice(1).toLowerCase(), idx)
  })
  let ip = 0
  let lastErrorLevel = 0
  let steps = 0
  const calls = []
  const resolveTarget = (raw) => raw.replace(/^"|"$/g, '')
  while (ip < lines.length) {
    if (++steps > 200) throw new Error('restore batch loop detected')
    const line = lines[ip].trim()
    ip += 1
    if (!line || line === '@echo off' || line.startsWith(':')) continue
    let m
    if ((m = /^if exist "([^"]+)" goto (\S+)$/i.exec(line))) {
      if (state.files.has(m[1])) ip = labels.get(m[2].toLowerCase())
      continue
    }
    if ((m = /^if not exist "([^"]+)" goto (\S+)$/i.exec(line))) {
      if (!state.files.has(m[1])) ip = labels.get(m[2].toLowerCase())
      continue
    }
    if ((m = /^if errorlevel 1 goto (\S+)$/i.exec(line))) {
      if (lastErrorLevel >= 1) ip = labels.get(m[1].toLowerCase())
      continue
    }
    if ((m = /^if exist "([^"]+)" del \/f \/q "([^"]+)"(?: >nul 2>&1)?$/i.exec(line))) {
      if (state.files.has(m[1])) state.files.delete(m[2])
      lastErrorLevel = 0
      continue
    }
    if ((m = /^del \/f \/q "([^"]+)"(?: >nul 2>&1)?$/i.exec(line))) {
      state.files.delete(m[1])
      lastErrorLevel = 0
      continue
    }
    if (/^del "%~f0"$/i.test(line)) {
      state.files.delete('%~f0')
      lastErrorLevel = 0
      continue
    }
    if ((m = /^exit \/b (\d+)$/i.exec(line))) {
      return { exitCode: Number(m[1]), calls }
    }
    if (line.includes('reg.exe" delete ')) {
      calls.push('reg-delete')
      lastErrorLevel = 0
      continue
    }
    if (line.includes('reg.exe" import ')) {
      calls.push('reg-import')
      lastErrorLevel = regImportExit
      continue
    }
    if (line.includes('reg.exe" add ') && line.includes('SEUOFFICE_RUNONCE')) {
      calls.push('runonce-reregister')
      state.runOnceRegistered = true
      lastErrorLevel = 0
      continue
    }
    if (line.startsWith('rmdir ') || line.startsWith('move ')) {
      calls.push(resolveTarget(line))
      lastErrorLevel = 0
      continue
    }
    throw new Error(`unhandled batch instruction in test simulator: ${line}`)
  }
  return { exitCode: 0, calls }
}

test('hooks.nsh RunOnce separates attempt completion from old .seuoffice-install-complete and retries reg import until exit 0', () => {
  const lines = extractRestoreBatchLines()
  assert.ok(
    lines.length > 0,
    'expected FileWrite restore batch script lines in NSIS_HOOK_PREINSTALL',
  )
  assert.equal(
    lines.some((line) => line.includes('${SEUOFFICE_COMPLETE_MARK}')),
    false,
    'RunOnce restore script must check the per-attempt completion marker, NOT static .seuoffice-install-complete',
  )

  // Scenario: previous Tauri folder was restored (so old .seuoffice-install-complete exists,
  // .previous is gone, and current attempt marker does NOT exist), then reg import fails.
  const state = {
    files: new Set([
      '$INSTDIR\\${SEUOFFICE_COMPLETE_MARK}',
      '${SEUOFFICE_UNINSTALL_PENDING}',
      '${SEUOFFICE_UNINSTALL_BACKUP}',
      '%~f0',
    ]),
    runOnceRegistered: false,
  }
  const firstRun = simulateRestoreBatch(lines, state, { regImportExit: 1 })
  assert.equal(firstRun.exitCode, 1, 'failed reg import must exit 1')
  assert.ok(
    firstRun.calls.includes('reg-import'),
    'must attempt reg import despite old complete mark',
  )
  assert.equal(state.runOnceRegistered, true, 'must re-register RunOnce on reg import failure')
  assert.ok(
    state.files.has('${SEUOFFICE_UNINSTALL_BACKUP}'),
    '.reg backup must be preserved after reg import failure',
  )
  assert.ok(
    state.files.has('${SEUOFFICE_UNINSTALL_PENDING}'),
    '.reg.pending marker must be preserved after reg import failure',
  )
  assert.ok(state.files.has('%~f0'), 'restore script must stay on disk for next RunOnce retry')

  // Next RunOnce retry: reg import succeeds (exit 0) -> pending, backup, and script are removed.
  state.runOnceRegistered = false
  const secondRun = simulateRestoreBatch(lines, state, { regImportExit: 0 })
  assert.equal(secondRun.exitCode, 0, 'retried reg import succeeding must exit 0')
  assert.ok(secondRun.calls.includes('reg-import'), 'second RunOnce must retry reg import')
  assert.equal(
    state.files.has('${SEUOFFICE_UNINSTALL_BACKUP}'),
    false,
    '.reg backup must be deleted only after reg import succeeds',
  )
  assert.equal(
    state.files.has('${SEUOFFICE_UNINSTALL_PENDING}'),
    false,
    '.reg.pending marker must be deleted after reg import succeeds',
  )
  assert.equal(state.files.has('%~f0'), false, 'restore script must self-delete on success')

  // Committed attempt: per-attempt marker exists -> cleans up without running reg import.
  const committedState = {
    files: new Set([
      '$INSTDIR\\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt',
      '${SEUOFFICE_UNINSTALL_PENDING}',
      '${SEUOFFICE_UNINSTALL_BACKUP}',
      '%~f0',
    ]),
    runOnceRegistered: false,
  }
  const committedRun = simulateRestoreBatch(lines, committedState, { regImportExit: 1 })
  assert.equal(committedRun.exitCode, 0)
  assert.equal(committedRun.calls.includes('reg-import'), false)
  assert.equal(committedState.files.has('${SEUOFFICE_UNINSTALL_BACKUP}'), false)
  assert.equal(committedState.files.has('${SEUOFFICE_UNINSTALL_PENDING}'), false)
  assert.equal(committedState.files.has('%~f0'), false)
})

test('hooks.nsh RunOnce restore script preserves backups and re-registers RunOnce if move or reg import fails', () => {
  const preinstall = hooks.slice(
    hooks.indexOf('!macro NSIS_HOOK_PREINSTALL'),
    hooks.indexOf('!macro SeuOfficeIcon'),
  )
  assert.match(preinstall, /if exist "\$INSTDIR" goto retry/)
  assert.match(
    preinstall,
    /move "\$INSTDIR\.previous" "\$INSTDIR"[\s\S]*?if errorlevel 1 goto retry/,
  )
  assert.match(
    preinstall,
    /reg\.exe"\s+import\s+"\$\{SEUOFFICE_UNINSTALL_BACKUP\}"[\s\S]*?if errorlevel 1 goto retry/,
  )
  assert.match(
    preinstall,
    /:retry[\s\S]*?reg\.exe"\s+add\s+"HKCU\\\$\{SEUOFFICE_RUNONCE\}"[\s\S]*?exit \/b 1/,
    'RunOnce restore script must re-register RunOnce and exit non-zero on failure',
  )
})

test('hooks.nsh seuoffice_failed verifies directory rename and reg import before deleting backup and RunOnce', () => {
  const failedBlock = hooks.slice(
    hooks.indexOf('seuoffice_failed:'),
    hooks.indexOf('seuoffice_started:'),
  )
  assert.match(
    failedBlock,
    /Rename "\$SeuOfficePrevious" "\$INSTDIR"[\s\S]*?\$\{If\} \$\{Errors\}[\s\S]*?\$\{OrIfNot\} \$\{FileExists\} "\$INSTDIR\\\$\{MAINBINARYNAME\}\.exe"/,
    'seuoffice_failed must check Rename success before cleaning up backup and RunOnce',
  )
  assert.match(
    failedBlock,
    /reg\.exe"\s+import\s+"\$\{SEUOFFICE_UNINSTALL_BACKUP\}"[\s\S]*?Pop \$0[\s\S]*?\$\{If\} \$0 != 0/,
    'seuoffice_failed must check reg.exe import exit code before cleaning up backup and RunOnce',
  )
  // Cleanup of backup and RunOnce must be gated behind rollback success, with a distinct failure error level.
  assert.match(
    failedBlock,
    /SetErrorLevel 4/,
    'seuoffice_failed must preserve backup/RunOnce and exit with distinct error level 4 if rollback fails',
  )
})

test('hooks.nsh removes the uninstall backup file after a committed install', () => {
  const afterStarted = hooks.slice(hooks.indexOf('seuoffice_started:'))
  assert.match(afterStarted, /Delete\s+"\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/)
})
