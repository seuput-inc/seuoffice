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

// cmd.exe reads a batch file one line at a time and reopens it for every
// line, so a script that deletes itself while its batch context is still
// active ends with "The batch file cannot be found." and exit code 1.
// `(goto) 2>nul` ends the batch context while the rest of its already-read
// line still runs, so the simulator accepts a self-delete only after it.
// state.files: files that exist; state.lockedFiles: files `del` cannot remove
// (del still exits 0); state.uninstallKey: whether the Uninstall key exists
// (default true); state.regDeleteFails: `reg delete` leaves the key in place.
function simulateRestoreBatch(lines, state, { regImportExit = 0 } = {}) {
  const labels = new Map()
  lines.forEach((line, idx) => {
    const trimmed = line.trim()
    if (trimmed.startsWith(':')) labels.set(trimmed.slice(1).toLowerCase(), idx)
  })
  state.uninstallKey ??= true
  const locked = state.lockedFiles ?? new Set()
  const del = (file) => {
    if (!locked.has(file)) state.files.delete(file)
  }
  let ip = 0
  let lastErrorLevel = 0
  let steps = 0
  let batchEnded = false
  const calls = []
  const resolveTarget = (raw) => raw.replace(/^"|"$/g, '')
  const jump = (label) => {
    if (!labels.has(label.toLowerCase())) throw new Error(`missing batch label: ${label}`)
    ip = labels.get(label.toLowerCase())
  }
  // Runs one command; returns { exitCode } when the script exits, 'jump' after a goto.
  const run = (line) => {
    let m
    if ((m = /^goto (\S+)$/i.exec(line))) {
      jump(m[1])
      return 'jump'
    }
    if ((m = /^if exist "([^"]+)" goto (\S+)$/i.exec(line))) {
      if (!state.files.has(m[1])) return undefined
      jump(m[2])
      return 'jump'
    }
    if ((m = /^if not exist "([^"]+)" goto (\S+)$/i.exec(line))) {
      if (state.files.has(m[1])) return undefined
      jump(m[2])
      return 'jump'
    }
    if ((m = /^if errorlevel 1 goto (\S+)$/i.exec(line))) {
      if (lastErrorLevel < 1) return undefined
      jump(m[1])
      return 'jump'
    }
    if ((m = /^if not errorlevel 1 goto (\S+)$/i.exec(line))) {
      if (lastErrorLevel >= 1) return undefined
      jump(m[1])
      return 'jump'
    }
    if (line === '(goto) 2>nul') {
      batchEnded = true
      return undefined
    }
    if (line.includes('findstr.exe" /x /c:"delete-only"')) {
      lastErrorLevel = state.deleteOnly ? 0 : 1
      return undefined
    }
    if ((m = /^if exist "([^"]+)" del \/f \/q "([^"]+)"(?: >nul 2>&1)?$/i.exec(line))) {
      if (state.files.has(m[1])) del(m[2])
      lastErrorLevel = 0
      return undefined
    }
    if ((m = /^del \/f \/q "([^"]+)"(?: >nul 2>&1)?$/i.exec(line))) {
      del(m[1])
      lastErrorLevel = 0
      return undefined
    }
    if (/^del "%~f0"$/i.test(line)) {
      state.files.delete('%~f0')
      if (!batchEnded) return { exitCode: 1, error: 'The batch file cannot be found.' }
      return undefined
    }
    if ((m = /^exit \/b (\d+)$/i.exec(line))) {
      return { exitCode: Number(m[1]) }
    }
    if (line.includes('reg.exe" delete ')) {
      calls.push('reg-delete')
      if (state.regDeleteFails && state.uninstallKey) {
        lastErrorLevel = 1
      } else {
        lastErrorLevel = state.uninstallKey ? 0 : 1
        state.uninstallKey = false
      }
      return undefined
    }
    if (line.includes('reg.exe" query ')) {
      lastErrorLevel = state.uninstallKey ? 0 : 1
      return undefined
    }
    if (line.includes('reg.exe" import ')) {
      calls.push('reg-import')
      lastErrorLevel = regImportExit
      if (regImportExit === 0) state.uninstallKey = true
      return undefined
    }
    if (line.includes('reg.exe" add ') && line.includes('SEUOFFICE_RUNONCE')) {
      calls.push('runonce-reregister')
      state.runOnceRegistered = true
      lastErrorLevel = 0
      return undefined
    }
    if (line.startsWith('rmdir ') || line.startsWith('move ')) {
      calls.push(resolveTarget(line))
      lastErrorLevel = 0
      return undefined
    }
    throw new Error(`unhandled batch instruction in test simulator: ${line}`)
  }
  while (ip < lines.length) {
    if (++steps > 200) throw new Error('restore batch loop detected')
    const line = lines[ip].trim()
    ip += 1
    if (!line || line === '@echo off' || line.startsWith(':')) continue
    for (const command of line.split(' & ')) {
      const result = run(command.trim())
      if (result === 'jump') break
      if (result) return { ...result, calls }
    }
    if (batchEnded) return { exitCode: lastErrorLevel, calls }
  }
  return { exitCode: lastErrorLevel, calls }
}

const SELF_DELETE_LINE = '(goto) 2>nul & del "%~f0" & exit /b 0'

test('hooks.nsh RunOnce restore script ends the batch before it deletes itself on both success lines', () => {
  const lines = extractRestoreBatchLines()
  // the only lines that name the script itself are the two success lines, each
  // ending the batch context before the delete and nothing read after it
  const selfDeletes = lines.flatMap((line, idx) => (line.includes('%~f0') ? [idx] : []))
  assert.deepEqual(
    selfDeletes.map((idx) => lines[idx]),
    [SELF_DELETE_LINE, SELF_DELETE_LINE],
  )
  assert.deepEqual(
    selfDeletes.map((idx) => lines[idx + 1]),
    [':committed', ':retry'],
    'each success line must be the last line of its branch',
  )
})

test('hooks.nsh RunOnce restore script exits 0 after a restore and deletes itself without a read error', () => {
  const lines = extractRestoreBatchLines()
  // the simulator has no folders: the move back succeeds and the exe check after it finds
  // the restored exe, which is put in place up front
  const restoredPrevious = {
    files: new Set([
      '$INSTDIR.previous\\${MAINBINARYNAME}.exe',
      '$INSTDIR\\${MAINBINARYNAME}.exe',
      '${SEUOFFICE_UNINSTALL_PENDING}',
      '${SEUOFFICE_UNINSTALL_BACKUP}',
      '%~f0',
    ]),
    runOnceRegistered: false,
  }
  const restored = simulateRestoreBatch(lines, restoredPrevious, { regImportExit: 0 })
  assert.deepEqual(
    { exitCode: restored.exitCode, error: restored.error },
    { exitCode: 0, error: undefined },
  )
  assert.ok(restored.calls.includes('reg-import'))
  assert.equal(restoredPrevious.files.has('%~f0'), false)
  assert.equal(restoredPrevious.runOnceRegistered, false)

  const committed = {
    files: new Set(['$INSTDIR\\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt', '%~f0']),
    runOnceRegistered: false,
  }
  const committedRun = simulateRestoreBatch(lines, committed, { regImportExit: 0 })
  assert.deepEqual(
    { exitCode: committedRun.exitCode, error: committedRun.error },
    { exitCode: 0, error: undefined },
  )
  assert.equal(committed.files.has('%~f0'), false)

  // a failed restore keeps the script for the re-registered RunOnce entry and exits 1
  const failed = {
    files: new Set(['${SEUOFFICE_UNINSTALL_PENDING}', '${SEUOFFICE_UNINSTALL_BACKUP}', '%~f0']),
    runOnceRegistered: false,
  }
  const failedRun = simulateRestoreBatch(lines, failed, { regImportExit: 1 })
  assert.deepEqual(
    { exitCode: failedRun.exitCode, error: failedRun.error },
    { exitCode: 1, error: undefined },
  )
  assert.ok(failed.files.has('%~f0'))
  assert.equal(failed.runOnceRegistered, true)
})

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
  const clear = afterStarted.indexOf('!insertmacro SeuOfficeClearRestoreState')
  assert.ok(writeAttempt !== -1 && writeAttempt < clear)
  const cleanup = (macroBody('SeuOfficeClearRestoreState') ?? []).join('\n')
  const delPending = cleanup.indexOf('Delete "${SEUOFFICE_UNINSTALL_PENDING}"')
  const delBackup = cleanup.indexOf('Delete "${SEUOFFICE_UNINSTALL_BACKUP}"')
  const delRunOnce = cleanup.indexOf(
    'DeleteRegValue HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"',
  )
  const delScript = cleanup.indexOf('Delete "${SEUOFFICE_RESTORE_SCRIPT}"')
  assert.ok(delPending !== -1 && delBackup !== -1 && delRunOnce !== -1)
  assert.ok(
    delPending < delBackup && delBackup < delRunOnce && delRunOnce < delScript,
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

// Every step of the RunOnce script is checked: a failed step keeps .reg.pending,
// the attempt marker, and the script, registers RunOnce again, and exits 1.
function expectRetry(run, state, kept) {
  assert.deepEqual({ exitCode: run.exitCode, error: run.error }, { exitCode: 1, error: undefined })
  assert.equal(state.runOnceRegistered, true, 'a failed step must register RunOnce again')
  for (const file of [...kept, '%~f0']) assert.ok(state.files.has(file), `${file} must be kept`)
}

test('hooks.nsh RunOnce delete-only restore retries when the Uninstall key is still there', () => {
  const lines = extractRestoreBatchLines()
  const state = {
    files: new Set(['${SEUOFFICE_UNINSTALL_PENDING}', '%~f0']),
    runOnceRegistered: false,
    deleteOnly: true,
    regDeleteFails: true,
  }
  expectRetry(simulateRestoreBatch(lines, state), state, ['${SEUOFFICE_UNINSTALL_PENDING}'])
  assert.equal(state.uninstallKey, true)

  state.regDeleteFails = false
  state.runOnceRegistered = false
  const retried = simulateRestoreBatch(lines, state)
  assert.equal(retried.exitCode, 0)
  assert.equal(state.uninstallKey, false)
  assert.equal(state.files.has('${SEUOFFICE_UNINSTALL_PENDING}'), false)
  assert.equal(state.files.has('%~f0'), false)
})

test('hooks.nsh RunOnce reg import restore retries without importing over a key it could not delete', () => {
  const lines = extractRestoreBatchLines()
  const state = {
    files: new Set(['${SEUOFFICE_UNINSTALL_PENDING}', '${SEUOFFICE_UNINSTALL_BACKUP}', '%~f0']),
    runOnceRegistered: false,
    regDeleteFails: true,
  }
  const run = simulateRestoreBatch(lines, state)
  expectRetry(run, state, ['${SEUOFFICE_UNINSTALL_PENDING}', '${SEUOFFICE_UNINSTALL_BACKUP}'])
  assert.equal(run.calls.includes('reg-import'), false)
})

test('hooks.nsh RunOnce committed cleanup keeps the attempt marker until .reg.pending is gone', () => {
  const lines = extractRestoreBatchLines()
  const marker = '$INSTDIR\\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt'
  const committed = () => ({
    files: new Set([
      marker,
      '${SEUOFFICE_UNINSTALL_PENDING}',
      '${SEUOFFICE_UNINSTALL_PENDING_TMP}',
      '${SEUOFFICE_UNINSTALL_BACKUP}',
      '%~f0',
    ]),
    runOnceRegistered: false,
  })
  // a .reg.pending left without its marker sends the next installer to the
  // delete-only branch, which removes the healthy Uninstall key
  const pendingLocked = { ...committed(), lockedFiles: new Set(['${SEUOFFICE_UNINSTALL_PENDING}']) }
  const run = simulateRestoreBatch(lines, pendingLocked)
  expectRetry(run, pendingLocked, [marker, '${SEUOFFICE_UNINSTALL_PENDING}'])
  assert.equal(run.calls.includes('reg-delete'), false)

  pendingLocked.lockedFiles.clear()
  pendingLocked.runOnceRegistered = false
  assert.equal(simulateRestoreBatch(lines, pendingLocked).exitCode, 0)
  assert.deepEqual([...pendingLocked.files], [])

  for (const file of [
    '${SEUOFFICE_UNINSTALL_PENDING_TMP}',
    '${SEUOFFICE_UNINSTALL_BACKUP}',
    marker,
  ]) {
    const state = { ...committed(), lockedFiles: new Set([file]) }
    expectRetry(simulateRestoreBatch(lines, state), state, [file])
  }
})

test('hooks.nsh RunOnce restore retries when a leftover backup or staging file cannot be removed', () => {
  const lines = extractRestoreBatchLines()
  for (const file of ['${SEUOFFICE_UNINSTALL_PENDING_TMP}', '${SEUOFFICE_UNINSTALL_BACKUP}']) {
    const state = {
      files: new Set([file, '%~f0']),
      runOnceRegistered: false,
      lockedFiles: new Set([file]),
    }
    expectRetry(simulateRestoreBatch(lines, state), state, [file])
  }
  // after a restore, a backup that cannot be removed also keeps the script
  const restored = {
    files: new Set(['${SEUOFFICE_UNINSTALL_PENDING}', '${SEUOFFICE_UNINSTALL_BACKUP}', '%~f0']),
    runOnceRegistered: false,
    lockedFiles: new Set(['${SEUOFFICE_UNINSTALL_BACKUP}']),
  }
  expectRetry(simulateRestoreBatch(lines, restored), restored, ['${SEUOFFICE_UNINSTALL_BACKUP}'])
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

function macroHeader(name) {
  return new RegExp(`^!macro ${name}\\b.*$`, 'm').exec(hooks)
}

function macroBody(name) {
  const header = macroHeader(name)
  if (header === null) return null
  const start = header.index + header[0].length + 1
  return hooks.slice(start, hooks.indexOf('!macroend', start)).split('\n')
}

function guiInitLines() {
  const lines = macroBody('MUI_FUNCTION_GUIINIT') ?? []
  const trimmed = lines.map((line) => line.trim())
  return lines.slice(trimmed.indexOf('Function .onGUIInit') + 1, trimmed.indexOf('FunctionEnd'))
}

// The sections MUI_FUNCTION_GUIINIT declares: MUI inserts it with the first
// language, before every section of the template, so they run first.
function sectionsBeforeTemplate() {
  const lines = macroBody('MUI_FUNCTION_GUIINIT') ?? []
  const trimmed = lines.map((line) => line.trim())
  const body = []
  let inside = false
  for (const [i, line] of trimmed.entries()) {
    if (line.startsWith('Section ')) inside = true
    else if (line === 'SectionEnd') inside = false
    else if (inside) body.push(lines[i])
  }
  return body
}

// hooks.nsh's numeric !defines, which the instructions read as numbers
const NUMBER_DEFINES = new Map(
  [...hooks.matchAll(/^!define (\w+) (\d+)$/gm)].map(([, name, number]) => [name, number]),
)

const TOKEN = /`[^`]*`|"[^"]*"|'[^']*'|\S+/g
const unquote = (token) => token.replace(/^(["'`])([\s\S]*)\1$/, '$2')
const ESCAPES = { t: '\t', r: '\r', n: '\n', '"': '"', "'": "'", '`': '`', $: '$' }

// Expands the hooks' macros, except those `stubs` stand in for (the template's
// and the plug-ins'); MUI's own outer-dialog setup does nothing here.
function expandMacros(lines, stubs) {
  const code = []
  const expand = (raw) => {
    for (const line of raw) {
      const trimmed = line.trim()
      if (!trimmed || trimmed.startsWith(';')) continue
      const m = /^!insertmacro (\w+)(.*)$/.exec(trimmed)
      if (!m || m[1] in stubs) {
        code.push(trimmed)
        continue
      }
      if (m[1] === 'MUI_GUIINIT_OUTERDIALOG') continue
      const body = macroBody(m[1])
      if (body === null) throw new Error(`unknown macro ${m[1]}`)
      const params = macroHeader(m[1])[0].split(/\s+/).slice(2)
      const args = (m[2].trim().match(TOKEN) ?? []).map(unquote)
      expand(body.map((l) => params.reduce((acc, p, i) => acc.replaceAll(`\${${p}}`, args[i]), l)))
    }
  }
  expand(lines)
  return code
}

// Runs NSIS lines: LogicLib's blocks and the instructions hooks.nsh uses where
// the template starts and enters the install section. `stubs` maps a macro to
// a function of the variables and its raw arguments (return 'quit' to end the
// installer); `messageBox` answers a MessageBox with the button's ID name.
// `world`, when given, is the user's files and HKCU for the file and registry
// instructions: files (paths), contents (path -> lines), locked (files Delete,
// RMDir and Rename leave in place), unreadable and unwritable (files FileOpen
// cannot open to read or to write), keys, stuckKeys (keys DeleteRegKey leaves),
// values ('key\\name'), exec (nsExec command -> exit code), started.
function runNsis(lines, vars, { stubs = {}, messageBox, silent = false, world } = {}) {
  const code = expandMacros(lines, stubs)
  const nextBranch = new Map()
  const endIf = new Map()
  const loopStart = new Map()
  const loopEnd = new Map()
  const blocks = []
  code.forEach((line, i) => {
    if (/^\$\{If(Not)?\} /.test(line)) blocks.push({ branches: [i] })
    else if (/^\$\{ElseIf\} /.test(line) || line === '${Else}') blocks.at(-1).branches.push(i)
    else if (line === '${EndIf}') {
      const { branches } = blocks.pop()
      branches.forEach((at, k) => {
        nextBranch.set(at, branches[k + 1] ?? i)
        endIf.set(at, i)
      })
    } else if (line === '${Do}') blocks.push({ start: i, breaks: [] })
    else if (line === '${Break}') blocks.findLast((b) => b.breaks).breaks.push(i)
    else if (line === '${Loop}') {
      const { start, breaks } = blocks.pop()
      loopStart.set(i, start)
      for (const b of breaks) loopEnd.set(b, i)
    }
  })
  assert.equal(blocks.length, 0, 'unclosed LogicLib block')

  const value = (token) =>
    unquote(token)
      .replace(/\$\{(\w+)\}/g, (all, name) => NUMBER_DEFINES.get(name) ?? all)
      .replace(/\$\\(.)|\$(R\d|\d|[A-Za-z_]\w*)/g, (all, esc, name) =>
        esc !== undefined ? (ESCAPES[esc] ?? all) : (vars[`$${name}`] ?? ''),
      )
  const tokens = (line) => line.match(TOKEN)
  let errors = false
  const condition = (expr) => {
    if (expr === '${Errors}') {
      const was = errors
      errors = false
      return was
    }
    if (expr === '${Silent}') return silent
    const exists = /^\$\{FileExists\} ("[^"]*")$/.exec(expr)
    if (exists) return world.files.has(value(exists[1]))
    const cmd = /^\$\{Cmd\} `(.*)`$/.exec(expr)
    if (cmd) {
      const box = /^MessageBox (\S+) ("[^"]*") (ID\w+)$/.exec(cmd[1])
      if (!box) throw new Error(`unhandled command condition: ${expr}`)
      return messageBox(value(box[2]), box[1]) === box[3]
    }
    const t = tokens(expr)
    if (t.length !== 3) throw new Error(`unhandled condition: ${expr}`)
    const [a, b] = [value(t[0]), value(t[2])]
    const ops = {
      'S==': () => a === b,
      '==': () => a.toLowerCase() === b.toLowerCase(),
      '!=': () => a.toLowerCase() !== b.toLowerCase(),
      '=': () => Number(a) === Number(b),
      '<>': () => Number(a) !== Number(b),
      '>=': () => Number(a) >= Number(b),
    }
    if (!(t[1] in ops)) throw new Error(`unhandled operator: ${expr}`)
    return ops[t[1]]()
  }
  // the header at `at` with its ${OrIf}/${AndIf} lines: [holds, first body line]
  const header = (at) => {
    const m = /^\$\{(If|IfNot|ElseIf)\} (.*)$/.exec(code[at])
    let holds = condition(m[2]) !== (m[1] === 'IfNot')
    let i = at + 1
    for (let c; (c = /^\$\{(Or|And)If(Not)?\} (.*)$/.exec(code[i] ?? '')); i += 1) {
      if ((c[1] === 'Or') !== holds) holds = condition(c[3]) !== (c[2] === 'Not')
    }
    return [holds, i]
  }
  const enter = (at) => {
    for (;;) {
      if (code[at] === '${EndIf}' || code[at] === '${Else}') return at + 1
      const [holds, body] = header(at)
      if (holds) return body
      at = nextBranch.get(at)
    }
  }

  // FileFunc's ${GetOptions}: the option's first character is the delimiter,
  // the rest matches without regard to case and may run on ("--updatedX")
  const getOptionFound = (option) =>
    (vars.$CMDLINE ?? '')
      .replace(/"[^"]*"/g, '')
      .toLowerCase()
      .includes(option.toLowerCase())
  const result = { quit: false, errorLevel: undefined, details: [], sleeps: [] }
  const stack = []
  const reading = new Map()
  // NSIS's Delete, RMDir and Rename set the error flag on what they cannot
  // remove or move; DeleteRegKey also on a key that is not there
  const fileOrRegistry = (t) => {
    const under = (dir) => [...world.files].filter((f) => f === dir || f.startsWith(`${dir}\\`))
    const [op, a, b] = t.slice(1).map(value)
    switch (t[0]) {
      case 'Delete':
        if (world.locked.has(op)) errors = true
        else world.files.delete(op)
        return true
      case 'RMDir': {
        for (const f of under(a)) {
          if (world.locked.has(f)) errors = true
          else world.files.delete(f)
        }
        return true
      }
      case 'Rename': {
        const moved = under(op)
        if (moved.length === 0 || moved.some((f) => world.locked.has(f))) {
          errors = true
          return true
        }
        for (const f of moved) {
          world.files.delete(f)
          world.files.add(a + f.slice(op.length))
        }
        return true
      }
      case 'FileOpen':
        if ((b === 'w' ? world.unwritable : world.unreadable)?.has(a)) {
          errors = true
          vars[t[1]] = ''
          return true
        }
        if (b === 'w') {
          world.files.add(a)
          world.contents.set(a, [])
        } else if (!world.files.has(a)) {
          errors = true
          vars[t[1]] = ''
          return true
        }
        vars[t[1]] = a
        reading.set(a, 0)
        return true
      case 'FileRead': {
        const at = reading.get(op)
        const line = (world.contents.get(op) ?? [])[at]
        vars[t[2]] = line === undefined ? '' : `${line}\r\n`
        reading.set(op, at + 1)
        return true
      }
      case 'FileWrite':
        world.contents.get(op).push(a.replace(/\r\n$/, ''))
        return true
      case 'FileClose':
      case 'SetOutPath':
        return true
      case '${TrimNewLines}':
        vars[t[2]] = op.replace(/[\r\n]+$/, '')
        return true
      case 'DeleteRegValue':
        world.values.delete(`${a}\\${b}`)
        return true
      case 'DeleteRegKey':
        if (!world.keys.has(a) || world.stuckKeys.has(a)) errors = true
        else world.keys.delete(a)
        return true
      case 'EnumRegKey':
        vars[t[1]] = ''
        if (!world.keys.has(b)) errors = true
        return true
      case 'nsExec::Exec':
        stack.push(String(world.exec(op)))
        return true
      case 'nsis_tauri_utils::RunAsUser':
        world.started.push(op)
        return true
      default:
        return false
    }
  }
  let steps = 0
  for (let pc = 0; pc < code.length;) {
    if (++steps > 100000) throw new Error('NSIS simulator loop')
    const line = code[pc]
    if (/^\$\{If(Not)?\} /.test(line)) {
      pc = enter(pc)
      continue
    }
    if (/^\$\{ElseIf\} /.test(line) || line === '${Else}') {
      pc = endIf.get(pc) + 1
      continue
    }
    if (line === '${Loop}') {
      pc = loopStart.get(pc) + 1
      continue
    }
    if (line === '${Break}') {
      pc = loopEnd.get(pc) + 1
      continue
    }
    pc += 1
    const t = tokens(line)
    if (
      line === '${EndIf}' ||
      line === '${Do}' ||
      /^!(ifdef|endif)\b/.test(line) ||
      t[0] === 'Call'
    )
      continue
    if (t[0] === '!insertmacro') {
      if (stubs[t[1]](vars, t.slice(2)) === 'quit') {
        result.quit = true
        return result
      }
    } else if (t[0] === 'ClearErrors') errors = false
    else if (t[0] === '${GetOptions}' && t[1] === '$CMDLINE') errors = !getOptionFound(value(t[2]))
    else if (t[0] === '${GetParameters}') {
      // FileFunc: the command line after the program's path and the spaces after it
      const cmdline = vars.$CMDLINE ?? ''
      const end = cmdline.startsWith('"') ? cmdline.indexOf('"', 1) : cmdline.indexOf(' ')
      vars[t[1]] = end === -1 ? '' : cmdline.slice(end + 1).replace(/^ +/, '')
    } else if (t[0] === 'Push') stack.push(value(t[1]))
    else if (t[0] === 'Pop') vars[t[1]] = stack.pop()
    else if (t[0] === 'StrLen') vars[t[1]] = String(value(t[2]).length)
    else if (t[0] === 'StrCpy') {
      // StrCpy user_var str [maxlen] [start_offset]
      let text = value(t[2])
      if (t.length > 4) {
        let offset = Number(value(t[4]))
        if (offset < 0) offset += text.length
        text = text.slice(Math.max(0, offset))
      }
      const max = t.length > 3 ? value(t[3]) : ''
      if (max !== '') {
        const n = Number(max)
        text = n >= 0 ? text.slice(0, n) : text.slice(0, Math.max(0, text.length + n))
      }
      vars[t[1]] = text
    } else if (t[0] === 'IntOp') {
      const [a, b] = [Number(value(t[2])), Number(value(t[4]))]
      const ops = {
        '+': a + b,
        '-': a - b,
        '*': a * b,
        '/': Math.trunc(a / b),
        '%': a % b,
      }
      if (!(t[3] in ops)) throw new Error(`unhandled IntOp: ${line}`)
      vars[t[1]] = String(ops[t[3]])
    } else if (t[0] === 'Sleep') {
      result.sleeps.push(Number(value(t[1])))
      world?.onSleep?.(result.sleeps)
    } else if (t[0] === 'MessageBox') {
      // a message box waits until someone answers it
      if (!messageBox) throw new Error(`a message box with no one to answer it: ${line}`)
      messageBox(value(t[2]), t[1])
    } else if (world && fileOrRegistry(t)) {
      // done by fileOrRegistry
    } else if (t[0] === 'DetailPrint') result.details.push(value(t[1]))
    else if (t[0] === 'SetErrorLevel') result.errorLevel = Number(value(t[1]))
    else if (t[0] === 'Quit') {
      result.quit = true
      return result
    } else throw new Error(`unhandled instruction in NSIS simulator: ${line}`)
  }
  return result
}

const SETUP = 'C:\\Users\\me\\Downloads\\SeuOffice-Setup-0.13.0.exe'
const commandLine = (parameters) => `"${SETUP}" ${parameters}`

// The template's .onInit (Tauri 2.12 installer.nsi): /P and /UPDATE with
// ${GetOptions} (first character the delimiter, any case).
function onInit(parameters) {
  const option = (name) => ` ${parameters}`.toLowerCase().includes(` ${name.toLowerCase()}`)
  return {
    $CMDLINE: commandLine(parameters),
    $PassiveMode: option('/P') ? '1' : '',
    $UpdateMode: option('/UPDATE') ? '1' : '',
  }
}

// The installer's start as the Tauri 2.12 template runs it: .onInit, then
// .onGUIInit (hooks.nsh's). Every page of the template (welcome, directory,
// finish) is skipped by SkipIfPassive. Its reinstall page, when a Tauri build
// of this same version is installed, takes PageLeaveReinstall's choice
// passively, and that choice (SemverCompare 0, radio state 0) runs the
// installed build's uninstaller unless $UpdateMode is 1. Then the sections in
// order: the hooks' own, then the WebView2 one, which installs a missing
// runtime unless $UpdateMode is 1.
function installerStart(parameters, { sameVersionInstalled = false } = {}) {
  const vars = { ...onInit(parameters), $0: 'kept', $R0: 'r0', $R4: 'r4', $R6: 'r6' }
  runNsis(guiInitLines(), vars)
  assert.equal(vars.$R0, 'r0', '.onGUIInit must keep $R0')
  assert.equal(vars.$R4, 'r4', '.onGUIInit must keep $R4')
  assert.equal(vars.$R6, 'r6', '.onGUIInit must keep $R6')
  const pagesShown = vars.$PassiveMode !== '1'
  const uninstallsSameVersion = sameVersionInstalled && !pagesShown && vars.$UpdateMode !== '1'
  runNsis(sectionsBeforeTemplate(), vars)
  return { vars, pagesShown, webview2Bootstrap: vars.$UpdateMode !== '1', uninstallsSameVersion }
}

function startSummary(parameters) {
  const { pagesShown, webview2Bootstrap } = installerStart(parameters)
  return { pagesShown, webview2Bootstrap }
}

// The start of NSIS_HOOK_PREINSTALL, up to its first ${EndIf}: whether the
// install section treats the run as an update.
function preinstallUpdateMode(parameters) {
  const lines = macroBody('NSIS_HOOK_PREINSTALL')
  const vars = { $CMDLINE: commandLine(parameters), $UpdateMode: '', $0: '' }
  runNsis(lines.slice(0, lines.findIndex((l) => l.trim() === '${EndIf}') + 1), vars)
  return vars.$UpdateMode === '1'
}

// NSIS_HOOK_PREINSTALL up to its check for a running app, over no Electron
// install, with the app open when it starts. `answers` are the person's
// buttons, in order; `closes` closes the app before that answer. The
// template's CheckIfAppIsRunning (utils.nsh) asks with OK/Cancel only when
// neither silent nor passive; otherwise it closes the app unasked
// (RmForceShutdown).
function preinstallWithAppOpen(
  parameters,
  { silent = false, answers = [], quitsAfterLooks = Infinity } = {},
) {
  const vars = silent ? onInit(parameters) : installerStart(parameters).vars
  // the app that started the update is still quitting: it is gone once it
  // has been looked for `quitsAfterLooks` times
  const app = { open: true, looks: 0 }
  const events = []
  const answer = () => {
    const next = answers.shift()
    if (next === undefined) throw new Error('asked more often than answered')
    if (next.closes) app.open = false
    return next.button
  }
  const stubs = {
    SeuOfficeFindElectronInstall: (v) => {
      v.$R9 = ''
    },
    SeuOfficeAppRunning: (v) => {
      app.looks += 1
      if (app.looks > quitsAfterLooks) app.open = false
      v.$R1 = app.open ? '1' : '0'
    },
    CheckIfAppIsRunning: (v) => {
      if (!app.open) return undefined
      if (silent || v.$PassiveMode === '1') {
        events.push('closed unasked')
        app.open = false
        return undefined
      }
      events.push('asked by the template')
      if (answer() !== 'IDOK') return 'quit'
      events.push('closed after OK')
      app.open = false
      return undefined
    },
  }
  const lines = macroBody('NSIS_HOOK_PREINSTALL')
  const lastCheck = lines.findLastIndex((l) => l.includes('CheckIfAppIsRunning'))
  const end = lines.findIndex((l, i) => i > lastCheck && l.trim() === '${EndIf}')
  const result = runNsis(lines.slice(0, end + 1), vars, {
    stubs,
    silent,
    messageBox: (text, flags) => {
      events.push(`asked: ${flags}`)
      return answer()
    },
  })
  return { ...result, events, appOpen: app.open, sleeps: result.sleeps }
}

// Rust's std::env::args() on Windows (library/std/src/sys/args/windows.rs),
// which the app reads its own arguments with.
function windowsArgs(cmdline) {
  const args = []
  const space = (c) => c === ' ' || c === '\t'
  let i = 0
  let cur = ''
  let inQuotes = false
  for (; i < cmdline.length; i += 1) {
    const c = cmdline[i]
    if (c === '"') inQuotes = !inQuotes
    else if (space(c) && !inQuotes) break
    else cur += c
  }
  args.push(cur)
  while (space(cmdline[i])) i += 1
  cur = ''
  inQuotes = false
  while (i < cmdline.length) {
    const c = cmdline[i++]
    if (space(c) && !inQuotes) {
      args.push(cur)
      cur = ''
      while (space(cmdline[i])) i += 1
    } else if (c === '\\') {
      let n = 1
      while (cmdline[i] === '\\') {
        n += 1
        i += 1
      }
      if (cmdline[i] === '"') {
        cur += '\\'.repeat(n >> 1)
        if (n % 2 === 1) {
          cur += '"'
          i += 1
        }
      } else cur += '\\'.repeat(n)
    } else if (c === '"' && inQuotes) {
      if (cmdline[i] === '"') {
        cur += '"'
        i += 1
      } else if (i < cmdline.length) inQuotes = false
      else break
    } else if (c === '"') inQuotes = true
    else cur += c
  }
  if (cur !== '' || inQuotes) args.push(cur)
  return args
}

function hooksSeeUpdated(cmdline) {
  const vars = { $CMDLINE: cmdline, $0: '' }
  runNsis(['!insertmacro SeuOfficeHasArg "--updated" $0'], vars)
  return vars.$0 === '1'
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
  assert.deepEqual(startSummary('--updated --force-run'), {
    pagesShown: false,
    webview2Bootstrap: true,
  })
  assert.deepEqual(startSummary('--force-run --updated'), {
    pagesShown: false,
    webview2Bootstrap: true,
  })
  // the CEF build's own updater: /UPDATE skips the WebView2 section as before
  assert.deepEqual(startSummary('--updated /UPDATE --force-run'), {
    pagesShown: false,
    webview2Bootstrap: false,
  })
  assert.deepEqual(startSummary('/P'), { pagesShown: false, webview2Bootstrap: true })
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
      startSummary(parameters),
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

test('hooks.nsh: an update finding the app open asks the person to close it and never closes it unasked', () => {
  for (const parameters of ['--updated --force-run', '--updated /UPDATE --force-run']) {
    // the person first leaves it open, then closes it: the update goes on
    const closed = preinstallWithAppOpen(parameters, {
      answers: [
        { button: 'IDRETRY', closes: false },
        { button: 'IDRETRY', closes: true },
      ],
    })
    assert.equal(closed.quit, false, parameters)
    assert.deepEqual(
      closed.events,
      ['asked: MB_ICONEXCLAMATION|MB_RETRYCANCEL', 'asked: MB_ICONEXCLAMATION|MB_RETRYCANCEL'],
      parameters,
    )

    // Cancel: the update stops before writing anything, the app stays open
    const kept = preinstallWithAppOpen(parameters, { answers: [{ button: 'IDCANCEL' }] })
    assert.equal(kept.quit, true, parameters)
    assert.equal(kept.errorLevel, 5, parameters)
    assert.equal(kept.appOpen, true, parameters)
    assert.ok(!kept.events.includes('closed unasked'), parameters)
  }

  // unchanged: a person running the installer gets the template's question,
  // and /P and /S keep the template's own behaviour
  assert.deepEqual(preinstallWithAppOpen('', { answers: [{ button: 'IDOK' }] }).events, [
    'asked by the template',
    'closed after OK',
  ])
  assert.deepEqual(preinstallWithAppOpen('/P').events, ['closed unasked'])
  assert.deepEqual(preinstallWithAppOpen('/S --updated --force-run', { silent: true }).events, [
    'closed unasked',
  ])
})

test('hooks.nsh: an update waits a while for the app that started it to finish quitting before it asks', () => {
  const looks = Number(NUMBER_DEFINES.get('SEUOFFICE_CLOSE_WAIT'))
  for (const parameters of ['--updated --force-run', '--updated /UPDATE --force-run']) {
    // electron-updater starts the installer and then quits: still closing at
    // the first look, gone a few looks later, and nobody is asked
    const quit = preinstallWithAppOpen(parameters, { quitsAfterLooks: 6 })
    assert.equal(quit.quit, false, parameters)
    assert.deepEqual(quit.events, [], parameters)
    assert.deepEqual(quit.sleeps, Array(6).fill(500), parameters)

    // gone on the last look of the wait: still not asked
    assert.deepEqual(
      preinstallWithAppOpen(parameters, { quitsAfterLooks: looks - 1 }).events,
      [],
      parameters,
    )

    // still open after the wait (reopened by the person): asked, the wait bounded
    const open = preinstallWithAppOpen(parameters, { answers: [{ button: 'IDCANCEL' }] })
    assert.equal(open.errorLevel, 5, parameters)
    assert.deepEqual(open.events, ['asked: MB_ICONEXCLAMATION|MB_RETRYCANCEL'], parameters)
    assert.deepEqual(open.sleeps, Array(looks - 1).fill(500), parameters)
  }
})

test('hooks.nsh: an update never runs the uninstaller of an installed build of the same version before the folder is set aside', () => {
  // a retry after an interrupted update from the Electron build leaves the
  // Tauri entry of this version; its uninstaller would delete the files the
  // install section is about to set aside as the previous version
  for (const parameters of [
    '--updated --force-run',
    '--force-run --updated',
    '--updated /UPDATE --force-run',
  ]) {
    const start = installerStart(parameters, { sameVersionInstalled: true })
    assert.equal(start.uninstallsSameVersion, false, parameters)
    assert.equal(start.pagesShown, false, parameters)
  }
  // WebView2 is still installed on the first update from Electron
  assert.equal(installerStart('--updated --force-run').webview2Bootstrap, true)
  // the template's own passive reinstall (/P) is unchanged
  assert.equal(installerStart('/P', { sameVersionInstalled: true }).uninstallsSameVersion, true)
})

test('hooks.nsh reads --updated as Windows splits the command line', () => {
  const setup = '"C:\\Program Files\\Setup.exe"'
  const cases = [
    [`${setup} --updated`, true],
    [`${setup} --force-run\t--updated`, true],
    [`${setup}\t--updated`, true],
    [`${setup} "--updated" --force-run`, true],
    [`${setup} "--upd"ated`, true],
    [`${setup} --updated""`, true],
    [`${setup} "a\\\\" --updated`, true],
    ['C:\\Setup.exe --updated', true],
    [`${setup} "--updated --force-run"`, false],
    [`${setup} --x="a --updated b"`, false],
    [`${setup} \\"--updated\\"`, false],
    [`${setup} "a\\" --updated"`, false],
    [`${setup} --updated\\`, false],
    [`${setup} --updatedX`, false],
    [`${setup} --UPDATED`, false],
    ['"C:\\a --updated b\\Setup.exe" --force-run', false],
  ]
  for (const [cmdline, expected] of cases) {
    assert.equal(windowsArgs(cmdline).slice(1).includes('--updated'), expected, `std: ${cmdline}`)
    assert.equal(hooksSeeUpdated(cmdline), expected, cmdline)
  }

  // any mix of the characters the rules turn on agrees with the app's reading
  const pieces = ['--updated', '--updated', ' ', ' ', '\t', '"', '"', '\\', 'x', '--force-run']
  let seed = 7
  const random = (n) => {
    seed = (seed * 1103515245 + 12345) % 2147483648
    return seed % n
  }
  for (let round = 0; round < 300; round += 1) {
    let cmdline = random(2) === 0 ? `${setup} ` : 'Setup.exe '
    const count = 1 + random(8)
    for (let k = 0; k < count; k += 1) cmdline += pieces[random(pieces.length)]
    assert.equal(
      hooksSeeUpdated(cmdline),
      windowsArgs(cmdline).slice(1).includes('--updated'),
      JSON.stringify(cmdline),
    )
  }
})

// ---- the installer's own cleanup of the restore state ----

const INSTDIR = 'C:\\Users\\me\\AppData\\Local\\SeuOffice'
const PENDING = '${SEUOFFICE_UNINSTALL_PENDING}'
const BACKUP = '${SEUOFFICE_UNINSTALL_BACKUP}'
const SCRIPT = '${SEUOFFICE_RESTORE_SCRIPT}'
const UNINSTALL_KEY = '${SEUOFFICE_UNINSTALL_KEY}'
const RUNONCE = '${SEUOFFICE_RUNONCE}\\${SEUOFFICE_RESTORE_VALUE}'
const EXE = `${INSTDIR}\\\${MAINBINARYNAME}.exe`
const attemptMarker = (attempt) => `${INSTDIR}\\\${SEUOFFICE_ATTEMPT_PREFIX}${attempt}`

// The user's files and HKCU while an attempt's restore state is in place:
// .reg.pending names the attempt and its mode, RunOnce runs the script, and
// the installed version's Uninstall key is there.
function restoreWorld(
  attempt,
  mode,
  { locked = [], unreadable = [], unwritable = [], stuckKeys = [], files = [] } = {},
) {
  const world = {
    files: new Set([PENDING, SCRIPT, EXE, ...files]),
    contents: new Map([[PENDING, [attempt, mode]]]),
    locked: new Set(locked),
    unreadable: new Set(unreadable),
    unwritable: new Set(unwritable),
    keys: new Set([UNINSTALL_KEY]),
    stuckKeys: new Set(stuckKeys),
    values: new Set([RUNONCE]),
    started: [],
    imports: 0,
    exec: (command) => {
      if (command.includes('reg.exe" import ')) {
        world.imports += 1
        world.keys.add(UNINSTALL_KEY)
      }
      return 0
    },
  }
  if (mode === 'backup') world.files.add(BACKUP)
  return world
}

function linesBetween(macro, from, to) {
  const lines = macroBody(macro)
  const start = lines.findIndex((l) => l.trim() === from)
  const end = lines.findIndex((l, i) => i > start && l.trim() === to)
  assert.ok(start !== -1 && end !== -1, `${macro} must hold ${from} before ${to}`)
  return lines.slice(start, end)
}

const keepInstalled = { SeuOfficeKeepInstalled: () => 'quit' }

// NSIS_HOOK_PREINSTALL's reconciliation of an earlier attempt's restore state,
// as the next installer runs it.
function reconcileOnNextInstall(world) {
  const lines = linesBetween(
    'NSIS_HOOK_PREINSTALL',
    '${If} ${FileExists} "${SEUOFFICE_UNINSTALL_PENDING}"',
    '${If} ${FileExists} "$INSTDIR\\${MAINBINARYNAME}.exe"',
  )
  return runNsis(lines, { $INSTDIR: INSTDIR }, { stubs: keepInstalled, world })
}

// NSIS_HOOK_POSTINSTALL once the new version stands, up to the updater cache.
function commitInstall(world, attempt) {
  const lines = linesBetween(
    'NSIS_HOOK_POSTINSTALL',
    'FileOpen $6 "$INSTDIR\\${SEUOFFICE_COMPLETE_MARK}" w',
    'CreateDirectory "${SEUOFFICE_UPDATER_CACHE}"',
  )
  const vars = {
    $INSTDIR: INSTDIR,
    $SeuOfficeAttempt: attempt,
    $SeuOfficePrevious: `${INSTDIR}.previous`,
    $SeuOfficeOldKey: '',
  }
  return runNsis(lines, vars, { world })
}

function assertRecoveryKept(world, attemptFile) {
  for (const file of [PENDING, SCRIPT, ...(attemptFile ? [attemptFile] : [])]) {
    assert.ok(world.files.has(file), `${file} must be kept`)
  }
  assert.ok(world.values.has(RUNONCE), 'the RunOnce entry must be kept')
}

test('hooks.nsh: a committed install that cannot remove .reg.pending keeps the attempt marker and RunOnce, and the next install keeps the healthy Uninstall key', () => {
  for (const mode of ['delete-only', 'backup']) {
    const attempt = '0.13.0-100-200'
    const marker = attemptMarker(attempt)
    const world = restoreWorld(attempt, mode, {
      locked: [PENDING],
      files: [`${INSTDIR}.previous\\\${MAINBINARYNAME}.exe`],
    })
    commitInstall(world, attempt)
    assertRecoveryKept(world, marker)
    if (mode === 'backup') assert.ok(world.files.has(BACKUP), 'the backup must be kept')
    // the previous version is no longer needed: RunOnce takes the committed branch
    assert.equal(world.files.has(`${INSTDIR}.previous\\\${MAINBINARYNAME}.exe`), false)

    // the next installer, .reg.pending still held: it stops before writing anything
    const held = reconcileOnNextInstall(world)
    assert.equal(held.quit, true, `${mode}: the next install must stop`)
    assert.ok(world.keys.has(UNINSTALL_KEY), `${mode}: the healthy Uninstall key must stay`)
    assert.equal(world.imports, 0, `${mode}: the old key must not be imported over it`)
    assertRecoveryKept(world, marker)

    // once .reg.pending can go, the committed state is cleared and the install goes on
    world.locked.clear()
    const freed = reconcileOnNextInstall(world)
    assert.equal(freed.quit, false)
    assert.ok(world.keys.has(UNINSTALL_KEY))
    assert.equal(world.imports, 0)
    assert.deepEqual(
      [...world.files].sort(),
      [EXE, `${INSTDIR}\\\${SEUOFFICE_COMPLETE_MARK}`].sort(),
    )
    assert.equal(world.values.has(RUNONCE), false)
  }
})

test('hooks.nsh: the next install touches no Uninstall key before it has read both lines of .reg.pending', () => {
  for (const mode of ['delete-only', 'backup']) {
    // a scan holds .reg.pending against reading and deleting alike, after a
    // committed install kept its restore state or while an attempt is open
    for (const committed of [true, false]) {
      const attempt = '0.13.0-100-200'
      const world = restoreWorld(attempt, mode, { locked: [PENDING], unreadable: [PENDING] })
      if (committed) world.files.add(attemptMarker(attempt))
      const result = reconcileOnNextInstall(world)
      assert.equal(result.quit, true, `${mode}: the next install must stop`)
      assert.ok(world.keys.has(UNINSTALL_KEY), `${mode}: the Uninstall key must stay`)
      assert.equal(world.imports, 0, `${mode}: nothing may be imported`)
      assertRecoveryKept(world, committed ? attemptMarker(attempt) : undefined)
      if (mode === 'backup') assert.ok(world.files.has(BACKUP))
    }

    // a .reg.pending cut short or with an unknown mode is no answer either
    for (const contents of [[], ['0.13.0-1-2'], ['', mode], ['0.13.0-1-2', 'other']]) {
      const world = restoreWorld('0.13.0-1-2', mode)
      world.contents.set(PENDING, contents)
      assert.equal(reconcileOnNextInstall(world).quit, true, `${mode} ${contents}`)
      assert.ok(world.keys.has(UNINSTALL_KEY))
      assert.equal(world.imports, 0)
      assertRecoveryKept(world)
    }
  }
})

test('hooks.nsh: a committed install that writes no attempt marker while .reg.pending is held keeps the previous version for RunOnce', () => {
  for (const mode of ['delete-only', 'backup']) {
    const attempt = '0.13.0-100-200'
    const previous = `${INSTDIR}.previous\\\${MAINBINARYNAME}.exe`
    const world = restoreWorld(attempt, mode, {
      locked: [PENDING],
      unwritable: [attemptMarker(attempt)],
      files: [previous],
    })
    commitInstall(world, attempt)
    assert.equal(world.files.has(attemptMarker(attempt)), false)
    assertRecoveryKept(world)
    // RunOnce's restore then moves the folder back together with the key
    assert.ok(world.files.has(previous), `${mode}: the previous version must stay`)

    // a marker that is written lets the previous version go
    const marked = restoreWorld(attempt, mode, { locked: [PENDING], files: [previous] })
    commitInstall(marked, attempt)
    assert.equal(marked.files.has(previous), false)
  }
})

test('hooks.nsh: a committed install clears its restore state when .reg.pending goes', () => {
  const attempt = '0.13.0-100-200'
  const world = restoreWorld(attempt, 'backup')
  commitInstall(world, attempt)
  assert.deepEqual([...world.files].sort(), [EXE, `${INSTDIR}\\\${SEUOFFICE_COMPLETE_MARK}`].sort())
  assert.equal(world.values.has(RUNONCE), false)
})

test('hooks.nsh: the next install keeps an interrupted attempt restore state when a step of its cleanup fails', () => {
  // delete-only: the failed Tauri key cannot be removed (DeleteRegKey's error
  // flag is no proof, as it is also set on a key that is gone)
  const stuck = restoreWorld('0.13.0-1-2', 'delete-only', { stuckKeys: [UNINSTALL_KEY] })
  assert.equal(reconcileOnNextInstall(stuck).quit, true)
  assertRecoveryKept(stuck)

  // delete-only and backup: .reg.pending cannot be removed after the restore
  for (const mode of ['delete-only', 'backup']) {
    const world = restoreWorld('0.13.0-1-2', mode, { locked: [PENDING] })
    assert.equal(reconcileOnNextInstall(world).quit, true, mode)
    assertRecoveryKept(world)
    if (mode === 'backup') assert.ok(world.files.has(BACKUP))
  }

  // the same attempts go through once nothing is held
  const deleteOnly = restoreWorld('0.13.0-1-2', 'delete-only')
  assert.equal(reconcileOnNextInstall(deleteOnly).quit, false)
  assert.equal(deleteOnly.keys.has(UNINSTALL_KEY), false)
  assert.deepEqual([...deleteOnly.files], [EXE])
  assert.equal(deleteOnly.values.has(RUNONCE), false)
  const backup = restoreWorld('0.13.0-1-2', 'backup')
  assert.equal(reconcileOnNextInstall(backup).quit, false)
  assert.equal(backup.imports, 1)
  assert.deepEqual([...backup.files], [EXE])
})

test('hooks.nsh: a rollback keeps RunOnce recovery while the failed key or .reg.pending is still there', () => {
  const failed = macroBody('NSIS_HOOK_POSTINSTALL')
  const lines = failed.slice(
    failed.findIndex((l) => l.trim() === 'seuoffice_failed:') + 1,
    failed.findIndex((l) => l.trim() === 'seuoffice_started:'),
  )
  const rollback = (mode, options) => {
    const world = restoreWorld('0.13.0-1-2', mode, {
      ...options,
      files: [`${INSTDIR}.previous\\\${MAINBINARYNAME}.exe`],
    })
    world.files.delete(EXE)
    world.files.add(`${INSTDIR}\\new.dll`)
    const vars = {
      $INSTDIR: INSTDIR,
      $SeuOfficePrevious: `${INSTDIR}.previous`,
      $SeuOfficeHadUninstall: mode === 'backup' ? '1' : '0',
    }
    return { world, result: runNsis(lines, vars, { world }) }
  }

  // the failed Tauri key stays: nothing is imported over it and RunOnce stays
  for (const mode of ['delete-only', 'backup']) {
    const { world, result } = rollback(mode, { stuckKeys: [UNINSTALL_KEY] })
    assert.equal(result.errorLevel, 4, mode)
    assert.equal(world.imports, 0)
    assertRecoveryKept(world)
  }

  // the restore went through but .reg.pending is held: the previous version
  // starts, and RunOnce finishes the cleanup
  const { world, result } = rollback('backup', { locked: [PENDING] })
  assert.equal(result.errorLevel, 3)
  assert.deepEqual(world.started, [EXE])
  assertRecoveryKept(world)
  assert.ok(world.files.has(BACKUP))

  const clean = rollback('backup', {})
  assert.equal(clean.result.errorLevel, 3)
  assert.deepEqual([...clean.world.files], [EXE])
  assert.equal(clean.world.values.has(RUNONCE), false)
})

// NSIS_HOOK_PREINSTALL setting the installed folder aside, its restore state
// already in place: the tries, then what the install does when they fail.
function setAsideLines() {
  const lines = macroBody('NSIS_HOOK_PREINSTALL')
  const start = lines.findIndex((l) => l.trim() === 'StrCpy $R8 0')
  const gaveUp = lines.findIndex(
    (l) =>
      l.trim() ===
      '!insertmacro SeuOfficeKeepInstalled "A file of the installed version is in use."',
  )
  assert.ok(start !== -1 && gaveUp > start)
  return lines.slice(start, gaveUp + 2)
}

test('hooks.nsh: an install that cannot set the folder aside keeps RunOnce while .reg.pending is held', () => {
  const lines = setAsideLines()
  for (const [locked, kept] of [
    [[EXE, PENDING], true],
    [[EXE], false],
  ]) {
    const world = restoreWorld('0.13.0-1-2', 'backup', { locked })
    const result = runNsis(
      lines,
      { $INSTDIR: INSTDIR, $SeuOfficePrevious: '' },
      { stubs: keepInstalled, world },
    )
    assert.equal(result.quit, true)
    assert.equal(world.files.has(PENDING), kept)
    assert.equal(world.files.has(BACKUP), kept)
    assert.equal(world.files.has(SCRIPT), kept)
    assert.equal(world.values.has(RUNONCE), kept)
  }
})

test('hooks.nsh: an update that finds a file of the installed version held stops after a few tries, waits for no answer and starts the installed version again', () => {
  const tries = Number(NUMBER_DEFINES.get('SEUOFFICE_SET_ASIDE_TRIES'))
  const notice = Number(NUMBER_DEFINES.get('SEUOFFICE_KEEP_NOTICE_MS'))
  for (const silent of [false, true]) {
    const world = restoreWorld('0.13.0-1-2', 'delete-only', { locked: [EXE] })
    const result = runNsis(
      setAsideLines(),
      { $INSTDIR: INSTDIR, $SeuOfficePrevious: '', $UpdateMode: '1' },
      { world, silent },
    )
    assert.equal(result.quit, true)
    assert.equal(result.errorLevel, 5)
    // a try a second apart, then the reason on the progress page for a while
    // unless silent; never a message box, which would wait for an answer
    assert.deepEqual(result.sleeps, [...Array(tries - 1).fill(1000), ...(silent ? [] : [notice])])
    assert.ok(result.details.some((d) => d.endsWith('The installed version stays.')))
    // nothing moved, and the installed version is started again
    assert.ok(world.files.has(EXE))
    assert.equal(world.files.has(`${INSTDIR}.previous\\\${MAINBINARYNAME}.exe`), false)
    assert.deepEqual(world.started, [EXE])
  }

  // a person who started the installer is told in a message box
  const asked = []
  const world = restoreWorld('0.13.0-1-2', 'delete-only', { locked: [EXE] })
  const result = runNsis(
    setAsideLines(),
    { $INSTDIR: INSTDIR, $SeuOfficePrevious: '', $UpdateMode: '' },
    { world, messageBox: (text, flags) => asked.push(flags) },
  )
  assert.equal(result.errorLevel, 5)
  assert.deepEqual(asked, ['MB_ICONSTOP|MB_OK'])
  assert.deepEqual(world.started, [])
})

test('hooks.nsh: a file held for a moment lets the update set the installed folder aside on a later try', () => {
  const world = restoreWorld('0.13.0-1-2', 'delete-only', { locked: [EXE] })
  world.onSleep = (sleeps) => {
    if (sleeps.length === 3) world.locked.clear()
  }
  const vars = { $INSTDIR: INSTDIR, $SeuOfficePrevious: '', $UpdateMode: '1' }
  const result = runNsis(setAsideLines(), vars, { world })
  assert.equal(result.quit, false)
  assert.equal(vars.$SeuOfficePrevious, `${INSTDIR}.previous`)
  assert.ok(world.files.has(`${INSTDIR}.previous\\\${MAINBINARYNAME}.exe`))
  assert.equal(world.files.has(EXE), false)
  assert.deepEqual(world.started, [])
})
