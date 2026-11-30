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

function simulatePendingStaging(
  stagingLines,
  {
    deleteFails = false,
    openWriteFails = false,
    readBackLines = null,
    attempt = '1.0.0-1-2',
    mode = 'delete-only',
  } = {},
) {
  let errorFlag = false
  let tmpExists = deleteFails
  let renamed = false
  let aborted = false
  const vars = { $6: '', $R0: '', $R1: '', $R2: mode, $SeuOfficeAttempt: attempt }
  const written = []
  let readIdx = 0

  // Minimal structured evaluator that faithfully models NSIS IfErrors clearing errorFlag on read.
  const stack = []
  const active = () => stack.every((frame) => frame.executing)
  const consumeErrors = () => {
    const was = errorFlag
    errorFlag = false
    return was
  }

  for (const raw of stagingLines) {
    const line = raw.trim()
    if (!line || line.startsWith(';')) continue

    if (line.startsWith('${If} ') || line.startsWith('${IfNot} ')) {
      const parentActive = active()
      if (!parentActive) {
        stack.push({ executing: false, matched: true, parentActive: false })
        continue
      }
      const negate = line.startsWith('${IfNot} ')
      const cond = line.replace(/^\$\{If(?:Not)?\}\s+/, '')
      let res
      if (cond === '${Errors}') res = consumeErrors()
      else if (cond === '${FileExists} "${SEUOFFICE_UNINSTALL_PENDING_TMP}"') res = tmpExists
      else if (cond === '$SeuOfficeHadUninstall == "1"') res = mode === 'backup'
      else if (cond === '$R0 != "$SeuOfficeAttempt"') res = vars.$R0 !== vars.$SeuOfficeAttempt
      else throw new Error(`unhandled staging If condition: ${line}`)
      if (negate) res = !res
      stack.push({ executing: res, matched: res, parentActive: true })
      continue
    }
    if (line.startsWith('${OrIf} ') || line.startsWith('${OrIfNot} ')) {
      const top = stack.at(-1)
      if (!top.parentActive || top.matched) continue
      const negate = line.startsWith('${OrIfNot} ')
      const cond = line.replace(/^\$\{OrIf(?:Not)?\}\s+/, '')
      let res
      if (cond === '${FileExists} "${SEUOFFICE_UNINSTALL_PENDING_TMP}"') res = tmpExists
      else if (cond === '$6 == ""') res = vars.$6 === ''
      else if (cond === '$R1 != "$R2"') res = vars.$R1 !== vars.$R2
      else throw new Error(`unhandled staging OrIf condition: ${line}`)
      if (negate) res = !res
      if (res) {
        top.executing = true
        top.matched = true
      }
      continue
    }
    if (line === '${Else}') {
      const top = stack.at(-1)
      top.executing = top.parentActive && !top.matched
      if (top.executing) top.matched = true
      continue
    }
    if (line === '${EndIf}') {
      stack.pop()
      continue
    }
    if (!active()) continue

    if (line === 'ClearErrors') {
      errorFlag = false
    } else if (line.startsWith('StrCpy ')) {
      const m = /^StrCpy\s+(\$\w+)\s+"([^"]*)"$/.exec(line)
      if (m) vars[m[1]] = m[2]
    } else if (line === 'Delete "${SEUOFFICE_UNINSTALL_PENDING_TMP}"') {
      if (deleteFails) errorFlag = true
      else tmpExists = false
    } else if (line === 'FileOpen $6 "${SEUOFFICE_UNINSTALL_PENDING_TMP}" w') {
      if (openWriteFails) {
        errorFlag = true
        vars.$6 = ''
      } else {
        vars.$6 = 'h-write'
        tmpExists = true
        written.length = 0
      }
    } else if (line === 'FileOpen $6 "${SEUOFFICE_UNINSTALL_PENDING_TMP}" r') {
      if (!tmpExists) {
        errorFlag = true
        vars.$6 = ''
      } else {
        vars.$6 = 'h-read'
        readIdx = 0
      }
    } else if (line.startsWith('FileWrite $6 ')) {
      const m = /^FileWrite \$6 "([^"]*)"$/.exec(line)
      if (m) {
        const val = m[1]
          .replace('$SeuOfficeAttempt', vars.$SeuOfficeAttempt)
          .replace('$R2', vars.$R2)
          .replace(/\$\\r\$\\n$/, '')
        written.push(val)
      }
    } else if (line.startsWith('FileRead $6 ')) {
      const targetVar = line.split(/\s+/)[2]
      const source = readBackLines ?? written
      vars[targetVar] = source[readIdx++] ?? ''
    } else if (line === 'FileClose $6' || line.startsWith('${TrimNewLines} ')) {
      // no-op in line-trimmed model
    } else if (
      line === 'Rename "${SEUOFFICE_UNINSTALL_PENDING_TMP}" "${SEUOFFICE_UNINSTALL_PENDING}"'
    ) {
      renamed = true
    } else if (line.startsWith('!insertmacro SeuOfficeKeepInstalled ')) {
      aborted = true
      return { renamed, aborted }
    }
  }
  return { renamed, aborted }
}

test('hooks.nsh P0-2: stale .tmp delete failure + FileOpen failure or mismatched 2-line read-back never renames to .reg.pending', () => {
  const preinstall = hooks.slice(
    hooks.indexOf('!macro NSIS_HOOK_PREINSTALL'),
    hooks.indexOf('!macro SeuOfficeIcon'),
  )
  const stagingStart = preinstall.indexOf(
    'WriteRegStr HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"',
  )
  const renamePendingIdx = preinstall.indexOf(
    'Rename "${SEUOFFICE_UNINSTALL_PENDING_TMP}" "${SEUOFFICE_UNINSTALL_PENDING}"',
  )
  assert.notEqual(stagingStart, -1)
  assert.notEqual(renamePendingIdx, -1)
  const stagingBlock = preinstall.slice(
    stagingStart,
    renamePendingIdx +
      'Rename "${SEUOFFICE_UNINSTALL_PENDING_TMP}" "${SEUOFFICE_UNINSTALL_PENDING}"'.length,
  )
  const stagingLines = stagingBlock.split('\n').slice(2)

  // Case 1 (exact Codex P0-2 bug): old .tmp Delete fails AND FileOpen fails -> must abort, NEVER Rename.
  const staleAndOpenFail = simulatePendingStaging(stagingLines, {
    deleteFails: true,
    openWriteFails: true,
  })
  assert.equal(
    staleAndOpenFail.renamed,
    false,
    'Rename must NEVER execute when Delete and FileOpen both fail',
  )
  assert.equal(staleAndOpenFail.aborted, true, 'must abort via SeuOfficeKeepInstalled on failure')

  // Case 2: FileOpen fails alone -> must abort immediately, NEVER Rename.
  const openFailOnly = simulatePendingStaging(stagingLines, {
    deleteFails: false,
    openWriteFails: true,
  })
  assert.equal(openFailOnly.renamed, false)
  assert.equal(openFailOnly.aborted, true)

  // Case 3: 2-line read-back detects stale/mismatched content -> must abort, NEVER Rename.
  const readBackMismatch = simulatePendingStaging(stagingLines, {
    readBackLines: ['1.0.0-1-2', 'wrong-mode'],
  })
  assert.equal(
    readBackMismatch.renamed,
    false,
    'Rename must NEVER execute when 2-line read-back verification fails',
  )
  assert.equal(readBackMismatch.aborted, true)

  // Case 4: clean write + matching 2-line read-back -> atomically Renames to .reg.pending.
  const cleanSuccess = simulatePendingStaging(stagingLines, { mode: 'delete-only' })
  assert.equal(cleanSuccess.aborted, false)
  assert.equal(cleanSuccess.renamed, true)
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

// The template (Tauri 2.12 installer.nsi) includes hooks.nsh before it declares
// `Var PassiveMode` and `Var UpdateMode`, so hooks.nsh may name them only inside
// macro bodies, which resolve variables where they are inserted.
function topLevelLinesOutsideMacros(source) {
  const lines = []
  let depth = 0
  for (const raw of source.split('\n')) {
    const line = raw.trim()
    if (line.startsWith('!macro ')) depth += 1
    else if (line === '!macroend') depth -= 1
    else if (depth === 0 && !line.startsWith(';')) lines.push(line)
  }
  return lines
}

function macroBody(name) {
  const start = hooks.indexOf(`!macro ${name}`)
  if (start === -1) return null
  const body = hooks.slice(hooks.indexOf('\n', start) + 1, hooks.indexOf('!macroend', start))
  return body.split('\n')
}

function guiInitLines() {
  const lines = macroBody('MUI_FUNCTION_GUIINIT')
  if (lines === null) return []
  const trimmed = lines.map((line) => line.trim())
  return lines.slice(trimmed.indexOf('Function .onGUIInit') + 1, trimmed.indexOf('FunctionEnd'))
}

// Runs a few lines of NSIS: the instructions hooks.nsh uses where the template
// starts and enters the install section. `parameters` is what ${GetParameters}
// gives: the command line without the installer's own path.
function runNsis(lines, vars, parameters) {
  const code = []
  const expand = (raw) => {
    for (const line of raw) {
      const trimmed = line.trim()
      const m = /^!insertmacro (\w+)(.*)$/.exec(trimmed)
      if (m && m[1] !== 'MUI_GUIINIT_OUTERDIALOG') {
        const body = macroBody(m[1])
        if (body === null) throw new Error(`unknown macro ${m[1]}`)
        const params = /^!macro \w+ (.*)$/
          .exec(hooks.slice(hooks.indexOf(`!macro ${m[1]}`)).split('\n')[0])[1]
          .split(/\s+/)
        const args = m[2].trim().match(/"[^"]*"|\S+/g) ?? []
        expand(
          body.map((l) =>
            params.reduce(
              (acc, p, i) => acc.replaceAll(`\${${p}}`, args[i].replace(/^"|"$/g, '')),
              l,
            ),
          ),
        )
      } else if (trimmed && !trimmed.startsWith(';')) code.push(trimmed)
    }
  }
  expand(lines)

  const stack = []
  const value = (token) =>
    token
      .replace(/^"|"$/g, '')
      .replace(/\$(R\d|\d|PassiveMode|UpdateMode)\b/g, (_, name) => vars[`$${name}`] ?? '')
  const tokens = (line) => line.match(/"[^"]*"|\S+/g)
  // the line that closes the block opened at `from` (blocks of one kind nest)
  const matching = (from, open, close) => {
    let depth = 0
    for (let i = from; i < code.length; i += 1) {
      if (open.some((prefix) => code[i].startsWith(prefix))) depth += 1
      if (code[i] === close && --depth === 0) return i
    }
    throw new Error(`no ${close} for line ${from}`)
  }
  // FileFunc's ${GetOptions}: the option's first character is the delimiter,
  // the rest matches without regard to case and may run on ("--updatedX")
  const getOptionFound = (option) =>
    parameters
      .replace(/"[^"]*"/g, '')
      .toLowerCase()
      .includes(option.toLowerCase())
  const IF = ['${If} ', '${IfNot} ']
  let errors = false
  const loops = []
  let steps = 0
  for (let pc = 0; pc < code.length; pc += 1) {
    if (++steps > 10000) throw new Error('NSIS simulator loop')
    const line = code[pc]
    const t = tokens(line)
    if (
      /^!(ifdef|endif)\b/.test(line) ||
      t[0] === 'Call' ||
      line.startsWith('!insertmacro MUI_GUIINIT_OUTERDIALOG')
    )
      continue
    if (t[0] === 'ClearErrors') errors = false
    else if (t[0] === '${GetOptions}' && t[1] === '$CMDLINE') errors = !getOptionFound(value(t[2]))
    else if (line === '${IfNot} ${Errors}') {
      if (errors) pc = matching(pc, IF, '${EndIf}')
    } else if (t[0] === 'Push') stack.push(value(t[1]))
    else if (t[0] === 'Pop') vars[t[1]] = stack.pop()
    else if (t[0] === '${GetParameters}') vars[t[1]] = parameters
    else if (t[0] === 'StrLen') vars[t[1]] = String(value(t[2]).length)
    else if (t[0] === 'StrCpy') {
      const src = value(t[2])
      vars[t[1]] = t.length > 3 ? src.substr(Number(value(t[4] ?? '0')), Number(value(t[3]))) : src
    } else if (t[0] === 'IntOp' && t[3] === '+')
      vars[t[1]] = String(Number(value(t[2])) + Number(value(t[4])))
    else if (line === '${Do}') loops.push(pc)
    else if (line === '${Loop}') pc = loops.at(-1)
    else if (line === '${Break}') {
      pc = matching(loops.pop(), ['${Do}'], '${Loop}')
    } else if (t[0] === '${If}' && t.length === 4 && ['S==', '==', '='].includes(t[2])) {
      const [a, b] = [value(t[1]), value(t[3])]
      const holds =
        t[2] === 'S=='
          ? a === b
          : t[2] === '=='
            ? a.toLowerCase() === b.toLowerCase()
            : Number(a) === Number(b)
      if (!holds) pc = matching(pc, IF, '${EndIf}')
    } else if (line === '${EndIf}') continue
    else throw new Error(`unhandled instruction in NSIS simulator: ${line}`)
  }
  return vars
}

// The installer's start as the Tauri 2.12 template runs it: .onInit reads /P
// and /UPDATE (${GetOptions}, first character the delimiter, any case), then
// .onGUIInit (hooks.nsh's). Every page of the template (welcome, directory,
// finish; the reinstall page leaves at once) is skipped by SkipIfPassive, and
// its WebView2 section, before the install section, installs a missing runtime
// unless $UpdateMode is 1.
function installerStart(parameters) {
  const option = (name) => ` ${parameters}`.toLowerCase().includes(` ${name.toLowerCase()}`)
  const vars = {
    $PassiveMode: option('/P') ? '1' : '',
    $UpdateMode: option('/UPDATE') ? '1' : '',
    $0: 'kept',
    $R0: 'r0',
    $R4: 'r4',
  }
  runNsis(guiInitLines(), vars, parameters)
  assert.equal(vars.$R0, 'r0', '.onGUIInit must keep $R0')
  assert.equal(vars.$R4, 'r4', '.onGUIInit must keep $R4')
  return {
    pagesShown: vars.$PassiveMode !== '1',
    webview2Bootstrap: vars.$UpdateMode !== '1',
  }
}

// The start of NSIS_HOOK_PREINSTALL, up to its first ${EndIf}: whether the
// install section treats the run as an update.
function preinstallUpdateMode(parameters) {
  const lines = macroBody('NSIS_HOOK_PREINSTALL')
  const vars = { $UpdateMode: '', $0: '' }
  runNsis(lines.slice(0, lines.findIndex((l) => l.trim() === '${EndIf}') + 1), vars, parameters)
  return vars.$UpdateMode === '1'
}

test('hooks.nsh names the template variables only inside macros', () => {
  const outside = topLevelLinesOutsideMacros(hooks).filter((line) =>
    /\$(PassiveMode|UpdateMode)\b/.test(line),
  )
  assert.deepEqual(outside, [])
})

test('hooks.nsh: an update started by the app shows no wizard page, a direct run keeps the wizard', () => {
  // electron-updater's install(false, true) in the Electron build: no page, and
  // WebView2 is still installed when it is missing (the first CEF install)
  assert.deepEqual(installerStart('--updated --force-run'), {
    pagesShown: false,
    webview2Bootstrap: true,
  })
  assert.deepEqual(installerStart('--force-run --updated'), {
    pagesShown: false,
    webview2Bootstrap: true,
  })
  // the CEF build's own updater: /UPDATE skips the WebView2 section as before
  assert.deepEqual(installerStart('--updated /UPDATE --force-run'), {
    pagesShown: false,
    webview2Bootstrap: false,
  })
  assert.deepEqual(installerStart('/P'), { pagesShown: false, webview2Bootstrap: true })
  // a person running the installer, and arguments that only look like --updated
  for (const parameters of [
    '',
    '--force-run',
    '--updatedX --force-run',
    '--updated=1',
    '--UPDATED',
    'x--updated',
  ]) {
    assert.deepEqual(
      installerStart(parameters),
      { pagesShown: true, webview2Bootstrap: true },
      parameters,
    )
  }

  // the install section reads --updated the same way
  assert.equal(preinstallUpdateMode('--updated --force-run'), true)
  assert.equal(preinstallUpdateMode('--force-run --updated'), true)
  assert.equal(preinstallUpdateMode('--updatedX --force-run'), false)
  assert.equal(preinstallUpdateMode('--force-run'), false)

  // MUI writes .onGUIInit from this macro: the redefinition must replace MUI2's, keeping its body
  const undef = hooks.indexOf('!macroundef MUI_FUNCTION_GUIINIT')
  assert.ok(undef !== -1 && undef < hooks.indexOf('!macro MUI_FUNCTION_GUIINIT'))
  const body = guiInitLines().join('\n')
  assert.match(body, /!insertmacro MUI_GUIINIT_OUTERDIALOG ""/)
  assert.match(body, /Call "\$\{MUI_PAGE_FUNCTION_GUIINIT\}"/)
  assert.match(body, /Call "\$\{MUI_CUSTOMFUNCTION_GUIINIT\}"/)
})
