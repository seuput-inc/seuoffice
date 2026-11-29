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
  // Must guard against unrecovered .previous BEFORE touching $INSTDIR.previous or overwriting backups.
  const unrecoveredGuard = preinstall.search(
    /\$\{If\} \$\{FileExists\} "\$INSTDIR\.previous\\\$\{MAINBINARYNAME\}\.exe"[\s\S]*?\$\{AndIfNot\} \$\{FileExists\} "\$INSTDIR\\\$\{SEUOFFICE_COMPLETE_MARK\}"/,
  )
  assert.notEqual(
    unrecoveredGuard,
    -1,
    'NSIS_HOOK_PREINSTALL must detect unrecovered .previous before deleting backups',
  )
  const firstRmPrevious = preinstall.indexOf('RMDir /r "$INSTDIR.previous"')
  assert.ok(
    unrecoveredGuard < firstRmPrevious,
    'unrecovered .previous guard must execute before removing $INSTDIR.previous',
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
    if ((m = /^goto (\S+)$/i.exec(line))) {
      ip = labels.get(m[1].toLowerCase())
      continue
    }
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
    if (line.includes('findstr.exe" /x /c:"delete-only"')) {
      lastErrorLevel = state.deleteOnly ? 0 : 1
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

test('hooks.nsh crash window 1: backup created before RunOnce registration and atomic .reg.pending staging never lock out retries', () => {
  const preinstall = hooks.slice(
    hooks.indexOf('!macro NSIS_HOOK_PREINSTALL'),
    hooks.indexOf('!macro SeuOfficeIcon'),
  )
  // .reg.pending must be staged to .reg.pending.tmp AFTER RunOnce registration, verified for errors,
  // and atomically renamed to .reg.pending BEFORE Rename "$INSTDIR" "$INSTDIR.previous".
  assert.match(hooks, /!define SEUOFFICE_UNINSTALL_PENDING_TMP\b/)
  assert.doesNotMatch(
    preinstall,
    /FileOpen \$6 "\$\{SEUOFFICE_UNINSTALL_PENDING\}" w/,
    'NSIS_HOOK_PREINSTALL must not write directly to .reg.pending; stage via .reg.pending.tmp and Rename atomically',
  )
  const writeRunOnce = preinstall.indexOf(
    'WriteRegStr HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"',
  )
  const stagePendingTmp = preinstall.indexOf('FileOpen $6 "${SEUOFFICE_UNINSTALL_PENDING_TMP}" w')
  const renamePending = preinstall.indexOf(
    'Rename "${SEUOFFICE_UNINSTALL_PENDING_TMP}" "${SEUOFFICE_UNINSTALL_PENDING}"',
  )
  const renamePrev = preinstall.indexOf('Rename "$INSTDIR" "$INSTDIR.previous"')
  assert.notEqual(writeRunOnce, -1)
  assert.notEqual(stagePendingTmp, -1)
  assert.notEqual(renamePending, -1)
  assert.notEqual(renamePrev, -1)
  assert.ok(
    writeRunOnce < stagePendingTmp && stagePendingTmp < renamePending && renamePending < renamePrev,
    'SEUOFFICE_UNINSTALL_PENDING must be staged to .tmp and atomically renamed AFTER RunOnce and BEFORE Rename',
  )

  // On installer retry, when .reg.pending is absent and no unrecovered .previous exists,
  // NSIS_HOOK_PREINSTALL must clean up any orphaned .reg and .reg.pending.tmp instead of blocking.
  const beforeExistingInstall = preinstall.slice(
    0,
    preinstall.indexOf('${If} ${FileExists} "$INSTDIR\\${MAINBINARYNAME}.exe"'),
  )
  assert.doesNotMatch(
    beforeExistingInstall,
    /\$\{OrIf\} \$\{FileExists\} "\$\{SEUOFFICE_UNINSTALL_BACKUP\}"[\s\S]*?SeuOfficeKeepInstalled/,
    'orphaned .reg without .reg.pending must not permanently block future installs',
  )
  assert.match(
    beforeExistingInstall,
    /\$\{IfNot\} \$\{FileExists\} "\$\{SEUOFFICE_UNINSTALL_PENDING\}"[\s\S]*?Delete "\$\{SEUOFFICE_UNINSTALL_BACKUP\}"/,
    'NSIS_HOOK_PREINSTALL must safely clean orphaned .reg when .reg.pending is absent',
  )
  assert.match(
    beforeExistingInstall,
    /Delete "\$\{SEUOFFICE_UNINSTALL_PENDING_TMP\}"/,
    'NSIS_HOOK_PREINSTALL must clean up any interrupted .reg.pending.tmp on retry',
  )

  // Simulate crash mid-staging (after FileOpen .reg.pending.tmp, BEFORE Rename to .reg.pending):
  // RunOnce must exit 0 without touching Uninstall key and clean up .reg.pending.tmp.
  const lines = extractRestoreBatchLines()
  const midStageCrashState = {
    files: new Set([
      '$INSTDIR\\${SEUOFFICE_COMPLETE_MARK}',
      '${SEUOFFICE_UNINSTALL_PENDING_TMP}',
      '%~f0',
    ]),
    runOnceRegistered: true,
    deleteOnly: false,
  }
  const run = simulateRestoreBatch(lines, midStageCrashState, { regImportExit: 0 })
  assert.equal(run.exitCode, 0, 'RunOnce after mid-staging .tmp crash must exit 0 cleanly')
  assert.equal(
    run.calls.includes('reg-delete'),
    false,
    'RunOnce must not delete Uninstall key when only incomplete .reg.pending.tmp exists',
  )
  assert.equal(
    midStageCrashState.files.has('${SEUOFFICE_UNINSTALL_PENDING_TMP}'),
    false,
    'RunOnce :done must clean up orphaned .reg.pending.tmp',
  )
  assert.equal(midStageCrashState.files.has('%~f0'), false)
})

test('hooks.nsh crash window 2: committed install cleans backups before RunOnce and reconciles on retry', () => {
  const afterStarted = hooks.slice(
    hooks.indexOf('seuoffice_started:'),
    hooks.indexOf('!macro NSIS_HOOK_PREUNINSTALL'),
  )
  const writeAttempt = afterStarted.indexOf(
    'FileOpen $6 "$INSTDIR\\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt" w',
  )
  const delPending = afterStarted.indexOf('Delete "${SEUOFFICE_UNINSTALL_PENDING}"')
  const delBackup = afterStarted.indexOf('Delete "${SEUOFFICE_UNINSTALL_BACKUP}"')
  const delRunOnce = afterStarted.indexOf(
    'DeleteRegValue HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"',
  )
  const delScript = afterStarted.indexOf('Delete "${SEUOFFICE_RESTORE_SCRIPT}"')
  assert.ok(writeAttempt !== -1 && delPending !== -1 && delBackup !== -1 && delRunOnce !== -1)
  assert.ok(
    writeAttempt < delPending &&
      delPending < delBackup &&
      delBackup < delRunOnce &&
      delRunOnce < delScript,
    'committed cleanup must remove .reg.pending and .reg BEFORE deleting RunOnce so crashes never orphan backups without RunOnce',
  )

  // If the user retries the installer before RunOnce runs after a crash between attempt-mark and cleanup,
  // NSIS_HOOK_PREINSTALL must detect the attempt marker recorded inside .reg.pending and reconcile cleanly.
  const preinstall = hooks.slice(
    hooks.indexOf('!macro NSIS_HOOK_PREINSTALL'),
    hooks.indexOf('!macro SeuOfficeIcon'),
  )
  assert.match(
    preinstall,
    /FileOpen \$6 "\$\{SEUOFFICE_UNINSTALL_PENDING\}" r[\s\S]*?\$\{FileExists\} "\$INSTDIR\\\$\{SEUOFFICE_ATTEMPT_PREFIX\}\$R0"/,
    'NSIS_HOOK_PREINSTALL must reconcile a committed attempt marker recorded in .reg.pending instead of blocking',
  )
})

test('hooks.nsh crash window 3: RunOnce never deletes Uninstall key unless .reg.pending exists', () => {
  const lines = extractRestoreBatchLines()
  const regRestoreIdx = lines.findIndex((line) => line.trim().toLowerCase() === ':reg_restore')
  assert.notEqual(regRestoreIdx, -1, 'expected :reg_restore label in RunOnce script')

  const afterRegRestore = lines.slice(regRestoreIdx + 1)
  const firstPendingCheck = afterRegRestore.findIndex((line) =>
    /if not exist "\$\{SEUOFFICE_UNINSTALL_PENDING\}" goto done/i.test(line.trim()),
  )
  const firstRegDelete = afterRegRestore.findIndex((line) => line.includes('reg.exe" delete '))
  assert.notEqual(
    firstPendingCheck,
    -1,
    ':reg_restore must check .reg.pending before deleting keys',
  )
  assert.notEqual(firstRegDelete, -1, ':reg_restore must delete failed Uninstall key when pending')
  assert.ok(
    firstPendingCheck < firstRegDelete,
    'RunOnce must NEVER run reg.exe delete before confirming SEUOFFICE_UNINSTALL_PENDING exists',
  )

  // Simulate Crash Window 3: seuoffice_failed already restored $INSTDIR and imported .reg,
  // deleted .reg.pending, and then crashed BEFORE deleting RunOnce.
  const stateAfterCrash3 = {
    files: new Set([
      '$INSTDIR\\${SEUOFFICE_COMPLETE_MARK}',
      '${SEUOFFICE_UNINSTALL_BACKUP}',
      '%~f0',
    ]),
    runOnceRegistered: true,
  }
  const run = simulateRestoreBatch(lines, stateAfterCrash3, { regImportExit: 0 })
  assert.equal(run.exitCode, 0, 'RunOnce after crash window 3 must exit 0 cleanly')
  assert.equal(
    run.calls.includes('reg-delete'),
    false,
    'RunOnce must NOT delete the already-restored Uninstall key when .reg.pending is absent',
  )
  assert.equal(run.calls.includes('reg-import'), false)
  assert.equal(
    stateAfterCrash3.files.has('${SEUOFFICE_UNINSTALL_BACKUP}'),
    false,
    'RunOnce :done should clean up any orphaned .reg left after .reg.pending was removed',
  )
  assert.equal(stateAfterCrash3.files.has('%~f0'), false)

  // Missing .reg while non-delete-only .reg.pending exists must fail closed (retry) without deleting Uninstall key.
  const missingRegState = {
    files: new Set(['${SEUOFFICE_UNINSTALL_PENDING}', '%~f0']),
    runOnceRegistered: false,
    deleteOnly: false,
  }
  const missingRegRun = simulateRestoreBatch(lines, missingRegState, { regImportExit: 0 })
  assert.equal(missingRegRun.exitCode, 1)
  assert.equal(missingRegRun.calls.includes('reg-delete'), false)
  assert.equal(missingRegState.runOnceRegistered, true)

  // Electron->Tauri delete-only pending rollback deletes the failed Tauri Uninstall key and cleans up.
  const deleteOnlyState = {
    files: new Set(['${SEUOFFICE_UNINSTALL_PENDING}', '%~f0']),
    runOnceRegistered: false,
    deleteOnly: true,
  }
  const deleteOnlyRun = simulateRestoreBatch(lines, deleteOnlyState, { regImportExit: 0 })
  assert.equal(deleteOnlyRun.exitCode, 0)
  assert.ok(deleteOnlyRun.calls.includes('reg-delete'))
  assert.equal(deleteOnlyState.files.has('${SEUOFFICE_UNINSTALL_PENDING}'), false)
  assert.equal(deleteOnlyState.files.has('%~f0'), false)
})
