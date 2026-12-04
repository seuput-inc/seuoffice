import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'

const script = readFileSync(join(import.meta.dirname, 'g6-windows.ps1'), 'utf8')
const winDesktop = readFileSync(join(import.meta.dirname, 'win-desktop.ps1'), 'utf8')
const g6Profile = readFileSync(join(import.meta.dirname, 'g6-profile.mjs'), 'utf8')

test('g6-windows.ps1 initializes IFEO ownership state before try and restores safely without deleting unowned keys', () => {
  const beforeTry = script.slice(0, script.indexOf('\ntry {'))
  assert.match(beforeTry, /\$ifeo\s*=/)
  assert.match(beforeTry, /\$ifeoOwned\s*=\s*\$false/)
  assert.match(beforeTry, /\$held\s*=\s*\$null/)
  assert.match(script, /function RestoreIfeo\b/)
  // Catch block must delegate to RestoreIfeo rather than unconditionally deleting $ifeo.
  const catchBlock = script.slice(script.indexOf('} catch {'))
  assert.match(catchBlock, /\bRestoreIfeo\b/)
  assert.doesNotMatch(catchBlock, /Remove-Item\s+-Force\s+-Path\s+\$ifeo/)
})

test('g6-windows.ps1 kill-installer waits for RunOnce + .previous backup and verifies registered command exit code', () => {
  assert.doesNotMatch(
    script,
    /if \(\$fault -eq 'kill-installer'\)\s*\{\s*Start-Sleep 5/,
    'kill-installer must not blindly sleep 5s before checking RunOnce/.previous',
  )
  assert.match(script, /RunOnce registration and \.previous backup/i)
  assert.match(script, /\$restoreExit\s*-ne\s*0|ExitCode\s*-ne\s*0/)
})

test('g6-windows.ps1 block-start and lock-file verify installer exit code and auto-restart without manual Start-Process fallback', () => {
  assert.match(script, /ExitCode\s*-ne\s*3/)
  // Must not mask rollback failure by manually launching $exe when rollback did not auto-restart it.
  assert.doesNotMatch(
    script,
    /if \(-not \$restored\) \{ \$restored = Start-Process -FilePath \$exe -PassThru \}/,
  )
  assert.match(script, /G6_FAULT_STAGE/)
  assert.match(script, /uninstallRestored/)
})

test('g6-windows.ps1 seeds Electron localStorage via temporary loopback CDP, reopens non-CDP, and passes DPAPI key via stdin only', () => {
  assert.doesNotMatch(
    script,
    /--dpapi-key-hex\b/,
    'g6-windows.ps1 must never pass DPAPI key secrets on CLI argv',
  )
  assert.match(script, /g6-profile\.mjs['"]\)\s+['"]seed-ls['"]|g6-profile\.mjs'\)\s+seed-ls/)
  assert.match(script, /g6-profile\.mjs['"]\)\s+['"]verify-ls['"]|g6-profile\.mjs'\)\s+verify-ls/)
  assert.match(script, /--dpapi-key-stdin/)
  assert.match(script, /--ls-file/)
  assert.match(script, /--wait-storage-seconds/)
  assert.match(script, /com\.seuput\.seuoffice/)
  // Must ensure the bridge running into the update loop is NOT launched with --remote-debugging-port.
  assert.match(script, /--remote-debugging-port=9229/)
  assert.match(script, /non-CDP|without --remote-debugging-port/i)
})

test('win-desktop.ps1 imports ephemeral proxy CA into LocalMachine\\Root silently with X.509v3 extensions and bounded openssl', () => {
  // Cert:\CurrentUser\Root triggers a modal CryptUI dialog on interactive Windows desktops and hangs CI.
  assert.doesNotMatch(
    winDesktop,
    /Cert:\\CurrentUser\\Root/i,
    'win-desktop.ps1 must never touch Cert:\\CurrentUser\\Root',
  )
  assert.match(winDesktop, /Import-Certificate\b[\s\S]*Cert:\\LocalMachine\\Root/)
  assert.match(winDesktop, /Cert:\\LocalMachine\\Root\\\$\(\$script:proxyCaThumbprint\)/)

  const ensureStart = winDesktop.indexOf('function EnsureProxyTls')
  const ensureEnd = winDesktop.indexOf('\nfunction CleanupProxyTls', ensureStart)
  assert.ok(ensureStart >= 0 && ensureEnd > ensureStart, 'EnsureProxyTls function must exist')
  const ensureBody = winDesktop.slice(ensureStart, ensureEnd)
  assert.match(ensureBody, /\bIsAdmin\b/)
  assert.match(ensureBody, /basicConstraints=critical,CA:TRUE/)
  assert.match(ensureBody, /keyUsage=critical,keyCertSign,cRLSign/)
  assert.match(ensureBody, /extendedKeyUsage=serverAuth/)
  assert.match(ensureBody, /subjectAltName=DNS:github\.com,DNS:api\.github\.com/)
  assert.match(ensureBody, /Invoke-BoundedProcess/)

  assert.match(winDesktop, /function Invoke-BoundedProcess\b/)
  assert.match(winDesktop, /StandardInput\.Close\(\)/)
  assert.match(winDesktop, /\$streams\.Wait\(\$slice\)/)
  assert.match(winDesktop, /-RedirectStandardError\s+\$errLogPath/)
  assert.match(winDesktop, /Step\s+'proxy-ready'/)
})

test('win-desktop.ps1 stages large installers and feed copies outside $Out in a temporary workDir cleaned in finally', () => {
  assert.match(winDesktop, /\$script:workDir\s*=\s*Join-Path\s+\$env:RUNNER_TEMP\b/)
  assert.doesNotMatch(
    winDesktop,
    /Join-Path\s+\$Out\s+'from'/,
    'downloaded origin installers must not live inside uploaded $Out',
  )
  assert.doesNotMatch(
    winDesktop,
    /Join-Path\s+\$Out\s+"feed-\$version"/,
    'copied feed installers must not live inside uploaded $Out',
  )
  assert.doesNotMatch(
    winDesktop,
    /Join-Path\s+\$Out\s+"feed-\$previousVersion"/,
    'previous feed directory must live in $script:workDir, not $Out',
  )
  assert.match(winDesktop, /\$dl\s*=\s*Join-Path\s+\$script:workDir\s+'from'/)
  assert.match(winDesktop, /\$dir\s*=\s*Join-Path\s+\$script:workDir\s+"feed-\$version"/)
  assert.match(
    winDesktop,
    /\$prevDir\s*=\s*Join-Path\s+\$script:workDir\s+"feed-\$previousVersion"/,
  )
  assert.match(winDesktop, /\$logPath\s*=\s*Join-Path\s+\$Out\s+"feed-\$version\.log"/)
  assert.match(winDesktop, /\$errLogPath\s*=\s*Join-Path\s+\$Out\s+"feed-\$version\.err\.log"/)

  const finallyBlock = winDesktop.slice(winDesktop.lastIndexOf('} finally {'))
  assert.match(finallyBlock, /Remove-PathVerified\s+\$script:workDir\b/)
})

test('win-desktop.ps1 leaves SEUOFFICE_USER_DATA unset in NoFeedRewrite mode so Tauri uses its real default WebView2 store', () => {
  assert.doesNotMatch(
    winDesktop,
    /^\$env:SEUOFFICE_USER_DATA\s*=\s*\$ud\s*$/m,
    'SEUOFFICE_USER_DATA must not be set unconditionally, or Tauri diverts WebView2 out of %LOCALAPPDATA%\\com.seuput.seuoffice',
  )
  assert.match(
    winDesktop,
    /if \(\$NoFeedRewrite\)[\s\S]*SetEnvironmentVariable\('SEUOFFICE_USER_DATA',\s*\$null,\s*'Process'\)/,
  )
  assert.match(winDesktop, /com\.seuput\.seuoffice/)
})

test('win-desktop.ps1 kill-installer waits for RunOnce registration and .previous backup instead of a blind 5s sleep', () => {
  assert.doesNotMatch(
    winDesktop,
    /if \(\$Fault -eq 'kill-installer' -and \$installer\)\s*\{\s*Start-Sleep 5/,
    'kill-installer must wait for RunOnce and .previous backup rather than blindly sleeping 5s',
  )
  const killStart = winDesktop.indexOf("if ($Fault -eq 'kill-installer' -and $installer)")
  const killEnd = winDesktop.indexOf("} elseif ($Fault -eq 'block-start'", killStart)
  assert.ok(killStart >= 0 && killEnd > killStart, 'kill-installer branch must exist')
  const killBody = winDesktop.slice(killStart, killEnd)
  assert.match(killBody, /SeuOfficeRestorePrevious/)
  assert.match(killBody, /seuoffice-restore-previous\.cmd/)
  assert.match(killBody, /\.previous/)
  assert.match(killBody, /Stop-InstallerAsCrash\s+\$installerLineage\s+30000/)
})

test('win-desktop.ps1 kill-installer re-reads RunOnce after installer exit, strictly validates command/args, runs registered command, and verifies cleanup (P0)', () => {
  assert.match(winDesktop, /function Resolve-RunOnceCommand\b/)
  const resolveStart = winDesktop.indexOf('function Resolve-RunOnceCommand')
  const resolveEnd = winDesktop.indexOf('\n}\n', resolveStart)
  assert.ok(resolveStart >= 0 && resolveEnd > resolveStart, 'Resolve-RunOnceCommand must exist')
  const resolveBody = winDesktop.slice(resolveStart, resolveEnd)
  // Must parse and reject malformed or unexpected RunOnce command strings.
  const patternMatch = resolveBody.match(/\$command\s+-notmatch\s+'([^']+)'/)
  assert.ok(patternMatch, 'Resolve-RunOnceCommand must validate command format with a strict regex')
  const commandRe = new RegExp(patternMatch[1], 'i')
  const validCmd =
    '"C:\\Windows\\System32\\cmd.exe" /c "C:\\Users\\runneradmin\\AppData\\Local\\seuoffice-restore-previous.cmd"'
  assert.match(validCmd, commandRe)
  for (const invalid of [
    'C:\\Windows\\System32\\cmd.exe /c C:\\Users\\runneradmin\\AppData\\Local\\seuoffice-restore-previous.cmd',
    '"C:\\Windows\\System32\\cmd.exe" /c "C:\\Users\\runneradmin\\AppData\\Local\\seuoffice-restore-previous.cmd" && calc.exe',
    '"C:\\Windows\\System32\\cmd.exe" /k "C:\\Users\\runneradmin\\AppData\\Local\\seuoffice-restore-previous.cmd"',
    '"C:\\Windows\\System32\\cmd.exe" /c "C:\\Users\\runneradmin\\AppData\\Local\\other.cmd" extra',
    '""',
  ]) {
    assert.doesNotMatch(invalid, commandRe, `must reject invalid RunOnce command: ${invalid}`)
  }
  assert.match(resolveBody, /System32\\cmd\.exe/)
  assert.match(resolveBody, /GetFullPath/)
  assert.match(resolveBody, /-ine\s+\$expectedCommand/)

  const killStart = winDesktop.indexOf("if ($Fault -eq 'kill-installer' -and $installer)")
  const killEnd = winDesktop.indexOf("} elseif ($Fault -eq 'block-start'", killStart)
  const killBody = winDesktop.slice(killStart, killEnd)
  const waitExitIdx = killBody.indexOf('Stop-InstallerAsCrash $installerLineage 30000')
  assert.ok(waitExitIdx > 0)
  const afterWait = killBody.slice(waitExitIdx)
  // Must re-read RunOnce from registry AFTER the installer tree is gone and run the validated registered command, not hardcoded `& cmd.exe /c $script`.
  assert.match(afterWait, /Get-ItemProperty\b[\s\S]*SeuOfficeRestorePrevious/)
  assert.match(afterWait, /Resolve-RunOnceCommand\b/)
  assert.doesNotMatch(
    afterWait,
    /&\s*cmd\.exe\s+\/c\s+\$script\b/,
    'must execute the validated registered RunOnce command instead of hardcoded cmd.exe /c $script',
  )
  assert.match(
    afterWait,
    /Start-Process\s+-FilePath\s+\$parsedRunOnce\.Executable\s+-ArgumentList\s+\$parsedRunOnce\.Arguments\b/,
  )
  assert.match(afterWait, /runOnceCleared/)
  assert.match(afterWait, /-not\s+\$recovery\.runOnceCleared/)
})

test('win-desktop.ps1 isolates finally cleanup steps, verifies CA removal, persists result.json, and exits non-zero on CA cleanup failure (P1-1)', () => {
  const cleanupStart = winDesktop.indexOf('function CleanupProxyTls')
  const cleanupEnd = winDesktop.indexOf('\nfunction WaitForProxyReady', cleanupStart)
  assert.ok(cleanupStart >= 0 && cleanupEnd > cleanupStart, 'CleanupProxyTls must exist')
  const cleanupBody = winDesktop.slice(cleanupStart, cleanupEnd)
  // Must verify the certificate is actually gone after Remove-Item.
  const removeIdx = cleanupBody.indexOf('Remove-Item -LiteralPath $certPath')
  assert.ok(removeIdx > 0)
  assert.match(
    cleanupBody.slice(removeIdx),
    /if\s*\(\s*Test-Path\s+-LiteralPath\s+\$certPath\s*\)\s*\{\s*throw\b/,
    'CleanupProxyTls must throw if the ephemeral CA still remains in LocalMachine\\Root',
  )

  const finallyBlock = winDesktop.slice(winDesktop.lastIndexOf('} finally {'))
  // Extract each top-level isolated try/catch block inside finally and verify each cleanup phase is isolated on its own.
  const tryBlocks = [
    ...finallyBlock.matchAll(/\n {2}try \{\n([\s\S]*?)\n {2}\} catch \{\n([\s\S]*?)\n {2}\}/g),
  ].map((m) => m[1])
  for (const call of [
    /RestoreStartBlock/,
    /\$held\.Dispose\(\)/,
    /Close-ProcessTrace/,
    /Stop-Process -Id \$script:feed\.Id/,
    /StopApp/,
    /CleanupProxyTls/,
    /\$script:workDir/,
    /\$script:webviewStatePaths/,
    /\bSave\b/,
  ]) {
    const owners = tryBlocks.filter((body) => call.test(body))
    assert.equal(owners.length, 1, `finally must isolate ${call} in its own dedicated try/catch`)
  }
  assert.ok(tryBlocks.length >= 8, 'finally must isolate every cleanup phase and Save separately')
  assert.match(finallyBlock, /\$script:result\.caCleanupFailed\s*=\s*\$true/)
  assert.match(finallyBlock, /\$script:result\.cleanupErrors\s*=/)
  assert.match(finallyBlock, /\$script:result\.passed\s*=\s*\$false/)
  assert.match(finallyBlock, /\bSave\b/)
  assert.match(finallyBlock, /if\s*\(\s*\$cleanupErrors\.Count\s*-gt\s*0\s*\)\s*\{\s*throw\b/)
})

test('win-desktop.ps1 preflight and cleanup WebView2 target paths match g6-profile.mjs 100% including SeuOffice\\EBWebView (P1-2)', () => {
  // Confirm g6-profile.mjs checks LOCALAPPDATA\com.seuput.seuoffice, LOCALAPPDATA\SeuOffice\EBWebView, and APPDATA\com.seuput.seuoffice.
  assert.match(g6Profile, /join\(localAppData,\s*APP_IDENTIFIER,\s*'EBWebView'/)
  assert.match(g6Profile, /join\(localAppData,\s*'SeuOffice',\s*'EBWebView'/)
  assert.match(g6Profile, /join\(appData,\s*APP_IDENTIFIER,\s*'EBWebView'/)

  const listMatch = winDesktop.match(/\$script:webviewStatePaths\s*=\s*@\(\n([\s\S]*?)\n\)/)
  assert.ok(listMatch, 'win-desktop.ps1 must define $script:webviewStatePaths')
  const listBody = listMatch[1]
  assert.match(listBody, /Join-Path\s+\$env:LOCALAPPDATA\s+'com\.seuput\.seuoffice'/)
  assert.match(listBody, /Join-Path\s+\$env:LOCALAPPDATA\s+'SeuOffice\\EBWebView'/)
  assert.match(listBody, /Join-Path\s+\$roaming\s+'com\.seuput\.seuoffice'/)

  // Preflight must check every path in $script:webviewStatePaths, and finally must clean them.
  const preflightBlock = winDesktop.slice(
    winDesktop.indexOf(
      'if ($NoFeedRewrite) {\n    foreach ($webviewDir in $script:webviewStatePaths)',
    ),
    winDesktop.indexOf("Step 'profile'"),
  )
  assert.ok(preflightBlock.length > 0, 'preflight must iterate $script:webviewStatePaths')
  const finallyBlock = winDesktop.slice(winDesktop.lastIndexOf('} finally {'))
  assert.match(finallyBlock, /foreach\s*\(\s*\$webviewDir\s+in\s+\$script:webviewStatePaths\s*\)/)
})

// Behavior checks run the real functions from win-desktop.ps1 under PowerShell 7
// (the runner shell). They are skipped where no pwsh is installed.
const winDesktopPath = join(import.meta.dirname, 'win-desktop.ps1')
const pwsh = process.env.PWSH || 'pwsh'
const hasPwsh =
  spawnSync(pwsh, ['-NoProfile', '-NonInteractive', '-Command', '1'], {
    encoding: 'utf8',
  }).status === 0
const needsPwsh = { skip: hasPwsh ? false : 'pwsh is not installed' }

// Functions that track and stop a process tree; every behavior check that
// waits on a process loads them with the function under test.
const treeFns = [
  'Get-ProcessParentMap',
  'Test-SameProcess',
  'New-ProcessTree',
  'Update-ProcessTree',
  'Close-ProcessTree',
  'Stop-ProcessTree',
  'Stop-ProcessTreeStatus',
]

// Loads the named top-level functions (and optionally the body of the final
// cleanup finally block as $finallyBlock) from win-desktop.ps1, then runs
// `body`. The body prints one JSON line, which is returned parsed.
function runPs(functions, body, extraEnv = {}) {
  const prelude = String.raw`
$ErrorActionPreference = 'Stop'
$PSStyle.OutputRendering = 'PlainText'
$tokens = $null; $parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:WIN_DESKTOP, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count -gt 0) { throw "win-desktop.ps1 parse error: $($parseErrors[0].Message) at line $($parseErrors[0].Extent.StartLineNumber)" }
foreach ($fnName in ($env:PS_FUNCS -split ',' | Where-Object { $_ })) {
  $def = $ast.Find({ param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $fnName }, $true)
  if (-not $def) { throw "win-desktop.ps1 has no function $fnName" }
  . ([scriptblock]::Create($def.Extent.Text))
}
$lastTry = @($ast.EndBlock.Statements | Where-Object { $_ -is [System.Management.Automation.Language.TryStatementAst] -and $_.Finally })[-1]
$finallyText = $lastTry.Finally.Extent.Text
$finallyBlock = [scriptblock]::Create($finallyText.Substring(1, $finallyText.Length - 2))
function Fail($message) { throw "FAIL: $message" }
`
  const res = spawnSync(pwsh, ['-NoProfile', '-NonInteractive', '-Command', prelude + body], {
    encoding: 'utf8',
    env: {
      ...process.env,
      ...extraEnv,
      WIN_DESKTOP: winDesktopPath,
      PS_FUNCS: functions.join(','),
      NODE_EXE: process.execPath,
    },
    timeout: 60000,
  })
  assert.equal(res.status, 0, `pwsh failed (${res.status}): ${res.stderr}\n${res.stdout}`)
  const line = res.stdout.trim().split(/\r?\n/).filter(Boolean).at(-1)
  return JSON.parse(line)
}

test('win-desktop.ps1 parses without PowerShell syntax errors', needsPwsh, () => {
  assert.deepEqual(runPs([], `@{ ok = $true } | ConvertTo-Json -Compress`), { ok: true })
})

test(
  'Test-RunOnceCleared enumerates value names with errors propagated and fails closed on lookup errors, empty values, and leftovers (P0)',
  needsPwsh,
  () => {
    const out = runPs(
      ['Test-RunOnceCleared'],
      String.raw`
$script:names = @()
$script:mode = 'ok'
function Get-Item { [CmdletBinding()] param([string]$LiteralPath)
  if ($script:mode -eq 'missing-key') { throw [System.Management.Automation.ItemNotFoundException]::new("Cannot find path $LiteralPath") }
  if ($script:mode -eq 'denied') { throw [System.UnauthorizedAccessException]::new('Requested registry access is not allowed.') }
  $key = [pscustomobject]@{ Name = $LiteralPath }
  if ($script:mode -eq 'enum-error') {
    $key | Add-Member ScriptMethod GetValueNames { throw [System.IO.IOException]::new('Illegal operation attempted on a registry key that has been marked for deletion.') }
  } else {
    $key | Add-Member ScriptMethod GetValueNames { $script:names }
  }
  return $key
}
function Get-ItemProperty { throw 'must enumerate value names instead of Get-ItemProperty' }
$k = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
$n = 'SeuOfficeRestorePrevious'
$cases = [ordered]@{}
$script:names = @('OneDrive'); $cases.absent = Test-RunOnceCleared $k $n
$script:names = @('OneDrive', 'SeuOfficeRestorePrevious'); $cases.leftover = Test-RunOnceCleared $k $n
# an empty REG_SZ still exists as a value name
$script:names = @('seuofficerestoreprevious'); $cases.emptyOrCase = Test-RunOnceCleared $k $n
$script:mode = 'denied'; $cases.denied = Test-RunOnceCleared $k $n
$script:mode = 'missing-key'; $cases.missingKey = Test-RunOnceCleared $k $n
$script:mode = 'enum-error'; $cases.enumError = Test-RunOnceCleared $k $n
$cases | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.equal(out.absent.cleared, true)
    assert.equal(out.absent.error ?? null, null)
    for (const name of ['leftover', 'emptyOrCase', 'denied', 'missingKey', 'enumError']) {
      assert.equal(out[name].cleared, false, `${name} must be recorded as not cleared`)
    }
    assert.match(out.denied.error, /registry access/)
    assert.match(out.enumError.error, /marked for deletion/)

    // The kill-installer branch must record runOnceCleared from Test-RunOnceCleared,
    // never from a SilentlyContinue property read that turns errors into "absent".
    const killStart = winDesktop.indexOf("if ($Fault -eq 'kill-installer' -and $installer)")
    const killEnd = winDesktop.indexOf("} elseif ($Fault -eq 'block-start'", killStart)
    const killBody = winDesktop.slice(killStart, killEnd)
    const afterRestore = killBody.slice(killBody.indexOf('$parsedRunOnce.Executable'))
    assert.match(afterRestore, /Test-RunOnceCleared\s+\$runOnce\s+'SeuOfficeRestorePrevious'/)
    assert.match(
      afterRestore,
      /\$recovery\.runOnceCleared\s*=\s*\(\$runOnceCheck\.cleared\s+-eq\s+\$true\)/,
    )
    assert.doesNotMatch(afterRestore, /Get-ItemProperty\b[^\n]*SilentlyContinue/)
  },
)

// Opens the process a test script spawned, named in its PID file by PID and
// spawn time, only while that very process runs: a process that took the PID
// later is never reported alive or killed.
const openSpawned = String.raw`
function Open-Spawned([string]$pidFile) {
  $id, $at = (Get-Content -Raw -LiteralPath $pidFile).Trim() -split ' '
  $spawned = [pscustomobject]@{ Id = [int]$id; Started = [datetime]::UnixEpoch.AddMilliseconds([long]$at) }
  try {
    $proc = [System.Diagnostics.Process]::GetProcessById($spawned.Id)
    $started = [pscustomobject]@{ Id = $proc.Id; Started = $proc.StartTime.ToUniversalTime() }
  } catch {
    return $null
  }
  if ($proc.HasExited -or -not (Test-SameProcess $started $spawned ([TimeSpan]::FromSeconds(3)))) {
    $proc.Dispose()
    return $null
  }
  return $proc
}
function Stop-Spawned([string]$pidFile) {
  $proc = Open-Spawned $pidFile
  if ($proc) { try { $proc.Kill() } finally { $proc.Dispose() } }
}
`

test(
  'Wait-ProcessExitBounded kills the whole process tree on timeout and fails; no unbounded process waits remain (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-tree-'))
    try {
      const out = runPs(
        [...treeFns, 'Wait-ProcessExitBounded'],
        openSpawned +
          String.raw`
$pidFile = Join-Path $env:TREE_DIR 'child.pid'
$parentJs = Join-Path $env:TREE_DIR 'parent.cjs'
Set-Content -LiteralPath $parentJs -Value "const c=require('child_process').spawn(process.execPath,['-e','setTimeout(()=>{},60000)'],{stdio:'ignore'});require('fs').writeFileSync(process.argv[2],c.pid+' '+Date.now());setTimeout(()=>{},60000)"
$parent = Start-Process -FilePath $env:NODE_EXE -ArgumentList @($parentJs, $pidFile) -PassThru -NoNewWindow
$null = $parent.Handle
for ($i = 0; $i -lt 100 -and -not (Test-Path -LiteralPath $pidFile); $i++) { Start-Sleep -Milliseconds 100 }
$failure = $null
try { Wait-ProcessExitBounded $parent 500 'stuck recovery command' } catch { $failure = $_.Exception.Message }
$childAlive = $true
for ($i = 0; $i -lt 50; $i++) {
  $child = Open-Spawned $pidFile
  if (-not $child) { $childAlive = $false; break }
  $child.Dispose()
  Start-Sleep -Milliseconds 100
}
if ($childAlive) { Stop-Spawned $pidFile }
$quickJs = Join-Path $env:TREE_DIR 'quick.cjs'
Set-Content -LiteralPath $quickJs -Value 'process.exit(7)'
$quick = Start-Process -FilePath $env:NODE_EXE -ArgumentList @($quickJs) -PassThru -NoNewWindow
$null = $quick.Handle
Wait-ProcessExitBounded $quick 30000 'quick command'
@{ failure = $failure; parentExited = $parent.HasExited; childAlive = $childAlive; quickExit = $quick.ExitCode } | ConvertTo-Json -Compress
`,
        { TREE_DIR: dir },
      )
      assert.match(out.failure, /timed out after 500ms/)
      assert.match(out.failure, /stuck recovery command/)
      assert.match(out.failure, /process tree/)
      assert.equal(out.parentExited, true)
      assert.equal(out.childAlive, false, 'grandchild must be terminated with the tree')
      assert.equal(out.quickExit, 7)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }

    assert.doesNotMatch(
      winDesktop,
      /\.WaitForExit\(\s*\)/,
      'every WaitForExit needs a finite timeout',
    )
    assert.doesNotMatch(
      winDesktop,
      /Start-Process\b[^\n]*\s-Wait\b/,
      'Start-Process -Wait has no deadline',
    )
    const killStart = winDesktop.indexOf("if ($Fault -eq 'kill-installer' -and $installer)")
    const killBody = winDesktop.slice(killStart)
    assert.match(killBody, /Wait-ProcessExitBounded\s+\$restoreProc\s+\d+/)
    assert.match(winDesktop, /Wait-ProcessExitBounded\s+\$p\s+\d+\s+'install/)
    const boundedStart = winDesktop.indexOf('function Invoke-BoundedProcess')
    const boundedBody = winDesktop.slice(boundedStart, winDesktop.indexOf('\n}\n', boundedStart))
    assert.match(boundedBody, /Stop-ProcessTreeStatus\s+\$tree/)
    assert.doesNotMatch(boundedBody, /try \{ \$proc\.Kill\(\) \} catch \{ \}/)
  },
)

test(
  'Remove-PathVerified re-checks absence after delete and fails closed on delete errors, silent leftovers, and lookup errors (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-rm-'))
    try {
      const out = runPs(
        ['Assert-PathAbsent', 'Remove-PathVerified'],
        String.raw`
$root = $env:RM_DIR
$cases = [ordered]@{}
function Try-Case([scriptblock]$sb) { try { & $sb; return 'ok' } catch { return "error: $($_.Exception.Message)" } }
$tree = Join-Path $root 'secrets'
New-Item -ItemType Directory -Force -Path (Join-Path $tree 'proxy-tls') | Out-Null
Set-Content -LiteralPath (Join-Path $tree 'proxy-tls/ca.key') -Value 'k'
$cases.removed = Try-Case { Remove-PathVerified $tree 'secrets' }
$cases.removedGone = -not (Test-Path -LiteralPath $tree)
$cases.missing = Try-Case { Remove-PathVerified (Join-Path $root 'never') 'secrets' }

# Remove-Item reports success but the item is still there.
$stuck = Join-Path $root 'stuck'
New-Item -ItemType Directory -Force -Path $stuck | Out-Null
function Remove-Item { [CmdletBinding()] param([string]$LiteralPath, [switch]$Recurse, [switch]$Force) }
$cases.silentLeftover = Try-Case { Remove-PathVerified $stuck 'WebView2 state' }
Microsoft.PowerShell.Management\Remove-Item Function:\Remove-Item

# Remove-Item itself fails.
function Remove-Item { [CmdletBinding()] param([string]$LiteralPath, [switch]$Recurse, [switch]$Force) throw [System.IO.IOException]::new('The process cannot access the file because it is being used by another process.') }
$cases.deleteError = Try-Case { Remove-PathVerified $stuck 'WebView2 state' }
Microsoft.PowerShell.Management\Remove-Item Function:\Remove-Item

# The absence check itself cannot read the path.
function Get-Item { [CmdletBinding()] param([string]$LiteralPath, [switch]$Force) throw [System.UnauthorizedAccessException]::new('Access to the path is denied.') }
$cases.lookupError = Try-Case { Assert-PathAbsent (Join-Path $root 'never') 'secrets' }
Microsoft.PowerShell.Management\Remove-Item Function:\Get-Item
$cases | ConvertTo-Json -Compress
`,
        { RM_DIR: dir },
      )
      assert.equal(out.removed, 'ok')
      assert.equal(out.removedGone, true)
      assert.equal(out.missing, 'ok')
      assert.match(out.silentLeftover, /^error: .*still present/)
      assert.match(out.deleteError, /^error: .*being used by another process/)
      assert.match(out.lookupError, /^error: .*denied/)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }

    // No cleanup may swallow delete errors.
    assert.doesNotMatch(winDesktop, /Remove-Item\b[^\n]*-Recurse[^\n]*SilentlyContinue/)
    const finallyBlock = winDesktop.slice(winDesktop.lastIndexOf('} finally {'))
    assert.match(finallyBlock, /Remove-PathVerified\s+\$script:secretsDir\b/)
    assert.match(finallyBlock, /Remove-PathVerified\s+\$script:workDir\b/)
    assert.match(finallyBlock, /Remove-PathVerified\s+\$webviewDir\b/)
  },
)

test(
  'final cleanup fails closed: WebView2/secrets cleanup errors and result.json save errors make the run fail (P1)',
  needsPwsh,
  () => {
    const out = runPs(
      [],
      String.raw`
function RestoreStartBlock { }
function StopApp { }
function CleanupProxyTls { }
function Close-ProcessTrace($trace) { }
$held = $null
$processStarts = $null
$script:feed = $null
$script:workDir = '/work'
$script:secretsDir = '/secrets'
$script:webviewStatePaths = @('/wv-a', '/wv-b', '/wv-c')
function Run-Finally([string[]]$failPaths, [bool]$saveFails, [bool]$noFeedRewrite) {
  $script:NoFeedRewrite = $noFeedRewrite
  $script:result = [ordered]@{ passed = $true }
  $script:attempted = [System.Collections.Generic.List[string]]::new()
  $script:saved = 0
  $script:failPaths = $failPaths
  $script:saveFails = $saveFails
  function Remove-PathVerified([string]$path, [string]$label) {
    $script:attempted.Add($path)
    if ($script:failPaths -contains $path) { throw "$label still present at $path" }
  }
  function Save { if ($script:saveFails) { throw 'disk full while writing result.json' }; $script:saved++ }
  $NoFeedRewrite = $noFeedRewrite
  $thrown = $null
  try { . $finallyBlock } catch { $thrown = $_.Exception.Message }
  return [ordered]@{
    thrown = $thrown; passed = $script:result.passed; saved = $script:saved
    attempted = @($script:attempted); caCleanupFailed = [bool]$script:result['caCleanupFailed']
    cleanupErrors = @($script:result['cleanupErrors'])
  }
}
$cases = [ordered]@{}
$cases.clean = Run-Finally @() $false $true
$cases.webview = Run-Finally @('/wv-a') $false $true
$cases.secrets = Run-Finally @('/secrets') $false $true
$cases.save = Run-Finally @() $true $true
$cases | ConvertTo-Json -Compress -Depth 5
`,
    )
    assert.equal(out.clean.thrown, null)
    assert.equal(out.clean.passed, true)
    assert.equal(out.clean.saved, 1)
    assert.deepEqual([...out.clean.attempted].sort(), [
      '/secrets',
      '/work',
      '/wv-a',
      '/wv-b',
      '/wv-c',
    ])

    // One WebView2 path failing must not skip the others, and the run must not pass.
    assert.match(out.webview.thrown, /wv-a/)
    assert.equal(out.webview.passed, false)
    assert.ok(out.webview.attempted.includes('/wv-b') && out.webview.attempted.includes('/wv-c'))
    assert.equal(out.webview.saved, 1, 'the failure must still be written to result.json')

    assert.match(out.secrets.thrown, /secrets/)
    assert.equal(out.secrets.passed, false)
    assert.equal(out.secrets.caCleanupFailed, false, 'secrets cleanup is not a CA cleanup failure')

    // A result.json that could not be written must end the run non-zero.
    assert.match(out.save.thrown ?? '', /result\.json|disk full/)
  },
)

// Run 46421341090: an error thrown outside Fail, then a failing trace close,
// left only the cleanup error in result.json and the log.
test(
  'an error thrown outside Fail stays the recorded failure and leads the cleanup error (P1)',
  needsPwsh,
  () => {
    const out = runPs(
      [],
      String.raw`
function RestoreStartBlock { }
function StopApp { }
function CleanupProxyTls { }
function Remove-PathVerified([string]$path, [string]$label) { }
function Save { }
function Close-ProcessTrace($trace) { throw "Event with identifier '38' does not exist." }
$held = $null
$script:feed = $null
$NoFeedRewrite = $false
$catchText = $lastTry.CatchClauses[0].Body.Extent.Text
$catchBlock = [scriptblock]::Create($catchText.Substring(1, $catchText.Length - 2))
$cases = [ordered]@{}
foreach ($case in @('thrown', 'failed')) {
  $script:result = [ordered]@{ passed = $false }
  $thrown = $null
  try {
    try {
      if ($case -eq 'failed') { $script:result.failure = 'the installer did not end' }
      throw 'the run broke'
    } catch { . $catchBlock } finally { . $finallyBlock }
  } catch { $thrown = $_.Exception.Message }
  $cases[$case] = [ordered]@{ thrown = $thrown; failure = $script:result.failure; cleanupErrors = @($script:result.cleanupErrors) }
}
$cases | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.equal(out.thrown.failure, 'the run broke')
    assert.match(
      out.thrown.thrown,
      /^the run broke; cleanup failed: CloseProcessTrace: Event with identifier '38'/,
    )
    assert.deepEqual(out.thrown.cleanupErrors, [
      "CloseProcessTrace: Event with identifier '38' does not exist.",
    ])
    // A failure Fail recorded first is kept.
    assert.equal(out.failed.failure, 'the installer did not end')
    assert.match(out.failed.thrown, /^the installer did not end; cleanup failed: /)
  },
)

test(
  'Invoke-BoundedProcess keeps its deadline when a child holds the output pipes, kills that child, and fails (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-pipe-'))
    try {
      const out = runPs(
        [...treeFns, 'Invoke-BoundedProcess'],
        openSpawned +
          String.raw`
$pidFile = Join-Path $env:PIPE_DIR 'child.pid'
$parentJs = Join-Path $env:PIPE_DIR 'parent.cjs'
# The child inherits stdout and stderr and outlives its parent by far.
Set-Content -LiteralPath $parentJs -Value "const c=require('child_process').spawn(process.execPath,['-e','setTimeout(()=>{},20000)'],{stdio:['ignore','inherit','inherit']});require('fs').writeFileSync(process.argv[2],c.pid+' '+Date.now());setTimeout(()=>process.exit(0),300)"
$clock = [Diagnostics.Stopwatch]::StartNew()
$failure = $null
try { Invoke-BoundedProcess $env:NODE_EXE @($parentJs, $pidFile) 1500 'run a child that keeps the pipes' } catch { $failure = $_.Exception.Message }
$elapsedMs = $clock.ElapsedMilliseconds
$child = Open-Spawned $pidFile
$childAlive = [bool]$child
if ($child) { $child.Dispose() }
Stop-Spawned $pidFile

$okJs = Join-Path $env:PIPE_DIR 'ok.cjs'
Set-Content -LiteralPath $okJs -Value "process.stdout.write('x'.repeat(200000));process.exit(0)"
$okFailure = $null
try { Invoke-BoundedProcess $env:NODE_EXE @($okJs) 30000 'run a quick command' } catch { $okFailure = $_.Exception.Message }
$badJs = Join-Path $env:PIPE_DIR 'bad.cjs'
Set-Content -LiteralPath $badJs -Value "process.stderr.write('broken');process.exit(3)"
$badFailure = $null
try { Invoke-BoundedProcess $env:NODE_EXE @($badJs) 30000 'run a failing command' } catch { $badFailure = $_.Exception.Message }
@{ failure = $failure; elapsedMs = $elapsedMs; childAlive = $childAlive; okFailure = $okFailure; badFailure = $badFailure } | ConvertTo-Json -Compress
`,
        { PIPE_DIR: dir },
      )
      assert.match(out.failure ?? '', /timed out after 1500ms/)
      assert.match(out.failure, /keeps the pipes/)
      assert.match(out.failure, /process tree killed/)
      assert.ok(out.elapsedMs < 1500 + 5000, `deadline overrun: ${out.elapsedMs}ms`)
      assert.equal(out.childAlive, false, 'the child holding the pipes must be killed')
      assert.equal(out.okFailure, null)
      assert.match(out.badFailure ?? '', /exit 3\): broken/)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },
)

test(
  'a bounded command tree takes in only the listed child itself, started no earlier than its parent, never a process that took its PID (P1)',
  needsPwsh,
  () => {
    const out = runPs(
      treeFns,
      String.raw`
$root = Start-Process -FilePath $env:NODE_EXE -ArgumentList @('-e', 'setTimeout(()=>{},30000)') -PassThru
$null = $root.Handle
Start-Sleep -Milliseconds 200
$other = Start-Process -FilePath $env:NODE_EXE -ArgumentList @('-e', 'setTimeout(()=>{},30000)') -PassThru
$null = $other.Handle
$cases = [ordered]@{}
try {
  $otherStarted = $other.StartTime.ToUniversalTime()
  $tree = New-ProcessTree $root
  # The listing named an earlier holder of the PID, ten seconds older.
  $script:links = @([pscustomobject]@{ Id = $other.Id; ParentId = $root.Id; Started = $otherStarted.AddSeconds(-10) })
  function Get-ProcessParentMap { $script:links }
  Update-ProcessTree $tree
  $cases.recycled = $tree.Members.Contains($other.Id)
  # A child listed under the root that started before it.
  $script:links = @([pscustomobject]@{ Id = $root.Id; ParentId = $other.Id; Started = $root.StartTime.ToUniversalTime() })
  $earlier = New-ProcessTree $other
  Update-ProcessTree $earlier
  $cases.olderChild = $earlier.Members.Contains($root.Id)
  Close-ProcessTree $earlier
  # The listed child itself.
  $script:links = @([pscustomobject]@{ Id = $other.Id; ParentId = $root.Id; Started = $otherStarted })
  Update-ProcessTree $tree
  $cases.listed = $tree.Members.Contains($other.Id)
  Close-ProcessTree $tree
} finally {
  $root.Kill()
  $other.Kill()
}
$cases | ConvertTo-Json -Compress
`,
    )
    assert.deepEqual(out, { recycled: false, olderChild: false, listed: true })
  },
)

// PowerShell numbers queued events without a lock, so two process trace
// events raised at once can share an EventIdentifier (run 46421341090:
// "Event with identifier '53' does not exist"). The identifier is forced
// equal here through its internal setter.
test(
  'trace events are drained from the real PowerShell queue exactly once, in order, even when two share an EventIdentifier; other sources stay queued (P1)',
  needsPwsh,
  () => {
    const out = runPs(
      ['Receive-QueuedEvents'],
      String.raw`
$queue = $ExecutionContext.Events.ReceivedEvents
$identifier = [System.Management.Automation.PSEventArgs].GetProperty('EventIdentifier')
$names = @('g6-start', 'g6-stop')
$data = { param($events) @($events | ForEach-Object { [string]$_.MessageData }) }
$start1 = New-Event -SourceIdentifier g6-start -MessageData 'start-1'
$null = New-Event -SourceIdentifier other -MessageData 'foreign'
$stop1 = New-Event -SourceIdentifier g6-stop -MessageData 'stop-1'
$identifier.SetValue($stop1, $start1.EventIdentifier)
$null = New-Event -SourceIdentifier g6-start -MessageData 'start-2'
$first = @(& $data @(Receive-QueuedEvents $queue $names))
$empty = @(& $data @(Receive-QueuedEvents $queue $names))
# An event that arrives after a drain under an identifier already read is
# still read by the next drain, never removed unread.
$late = New-Event -SourceIdentifier g6-stop -MessageData 'stop-2'
$identifier.SetValue($late, $start1.EventIdentifier)
$second = @(& $data @(Receive-QueuedEvents $queue $names))
@{
  first = $first; empty = $empty; second = $second
  left = @(& $data @(Get-Event))
} | ConvertTo-Json -Compress
`,
    )
    assert.deepEqual(out.first, ['start-1', 'stop-1', 'start-2'])
    assert.deepEqual(out.empty, [])
    assert.deepEqual(out.second, ['stop-2'])
    assert.deepEqual(out.left, ['foreign'])
    // Removal by identifier is what lost or double-removed the twins.
    const code = winDesktop
      .split('\n')
      .filter((line) => !line.trim().startsWith('#'))
      .join('\n')
    assert.doesNotMatch(code, /\bRemove-Event\b/)
  },
)

// Functions that trace process starts and exits and rebuild a lineage from them.
const lineageFns = [
  'Get-ProcessParentMap',
  'Test-SameProcess',
  'Receive-QueuedEvents',
  'New-ProcessTrace',
  'Start-ProcessTrace',
  'Close-ProcessTrace',
  'Read-ProcessTrace',
  'Sync-ProcessTrace',
  'Get-ProcessTimeline',
  'Get-ProcessLineage',
  'Open-ListedProcess',
  'Test-ProcessPathAllowed',
  'New-ProcessLineage',
  'Get-LineageSurvivors',
  'Format-LineageProcesses',
  'Stop-InstallerLineage',
  'Stop-InstallerLineageStatus',
  'Stop-InstallerAsCrash',
  'Wait-LineageEnded',
  'Wait-InstallerExit',
  'Wait-InstallerState',
]

// An injected machine: Get-ProcessParentMap returns $script:listing, the
// trace returns what is queued, and every canary reports its start and exit
// as soon as it starts (records held back in $late arrive with it). Times
// are seconds after $t0.
const fakeTrace = String.raw`
$script:listing = @()
function Get-ProcessParentMap { $script:listing }
$queue = [System.Collections.Generic.List[object]]::new()
$late = [System.Collections.Generic.List[object]]::new()
$script:nextCanary = 90000
$t0 = [datetime]::UtcNow.AddSeconds(-60)
function Lst([int]$id, [int]$parent, $s) {
  [pscustomobject]@{ Id = $id; ParentId = $parent; Started = if ($null -eq $s) { $null } else { $t0.AddSeconds($s) } }
}
function Rec([string]$kind, [int]$id, [int]$parent, [string]$name, [double]$s) {
  [pscustomobject]@{ Kind = $kind; Id = $id; ParentId = $parent; Name = $name; Time = $t0.AddSeconds($s) }
}
function New-FakeCanary([int]$id, [datetime]$started) {
  $canary = [pscustomobject]@{ Id = $id; StartTime = $started }
  $canary | Add-Member ScriptMethod WaitForExit { param($ms) $true }
  $canary | Add-Member ScriptMethod Kill { }
  $canary | Add-Member ScriptMethod Dispose { }
  $canary
}
function New-FakeTrace($existing) {
  $script:listing = @($existing)
  $queue.Clear()
  $late.Clear()
  New-ProcessTrace -Read { $queue.ToArray(); $queue.Clear() } -StartCanary {
    $id = ++$script:nextCanary
    $now = [datetime]::UtcNow
    $queue.AddRange($late)
    $late.Clear()
    $queue.Add([pscustomobject]@{ Kind = 'start'; Id = $id; ParentId = $PID; Name = 'canary'; Time = $now })
    $queue.Add([pscustomobject]@{ Kind = 'stop'; Id = $id; ParentId = $PID; Name = 'canary'; Time = $now.AddMilliseconds(5) })
    New-FakeCanary $id $now
  } -Close { }
}
function New-FakeLineage($trace, [int]$id, [double]$s) {
  @{ Trace = $trace; Process = [pscustomobject]@{ Id = $id }; Started = $t0.AddSeconds($s) }
}
function Get-Outcome($lineage) {
  try {
    $state = Get-LineageSurvivors $lineage
    'survivors: ' + ((@($state.Survivors) | ForEach-Object { $_.Id } | Sort-Object) -join ',')
  } catch {
    'error: ' + $_.Exception.Message
  }
}
`

test(
  'the trace rebuilds a lineage: exited parents still link children, a PID taken over links to its new holder only, and lost or malformed records and a silent trace fail closed (P1)',
  needsPwsh,
  () => {
    const out = runPs(
      lineageFns,
      fakeTrace +
        String.raw`
$cases = [ordered]@{}
$tolerance = [TimeSpan]::FromSeconds(3)
$a = [pscustomobject]@{ Id = 7; ParentId = 1; Started = $t0 }
$cases.same = @(
  (Test-SameProcess $a ([pscustomobject]@{ Id = 7; ParentId = 1; Started = $t0.AddSeconds(3) }) $tolerance),
  (Test-SameProcess $a ([pscustomobject]@{ Id = 7; ParentId = 1; Started = $t0.AddMilliseconds(3001) }) $tolerance),
  (Test-SameProcess $a ([pscustomobject]@{ Id = 8; ParentId = 1; Started = $t0 }) $tolerance),
  (Test-SameProcess $a ([pscustomobject]@{ Id = 7; ParentId = 2; Started = $t0 }) $tolerance),
  (Test-SameProcess $a ([pscustomobject]@{ Id = 7; Started = $t0 }) $tolerance)
)
$cases.noStart = $null
try { $null = Test-SameProcess $a ([pscustomobject]@{ Id = 7; Started = $null }) $tolerance } catch { $cases.noStart = $_.Exception.Message }

$trace = New-FakeTrace @((Lst $PID 1 -100), (Lst 50 1 -100))
$queue.AddRange(@(
  (Rec start 100 50 'installer' 1), (Rec start 200 100 'mid' 2), (Rec start 400 200 'gc' 3), (Rec stop 200 100 'mid' 4),
  # PID 200 is taken by an unrelated process once the middle child exited.
  (Rec start 200 50 'unrelated' 10), (Rec start 300 200 'unrelated-child' 11), (Rec start 500 400 'great-grandchild' 12),
  # PID 600 is taken over without an exit record: the new start ends the old holder.
  (Rec start 600 100 'helper' 13), (Rec start 600 50 'unrelated-helper' 14), (Rec start 700 600 'unrelated-helper-child' 15)
))
Read-ProcessTrace $trace
$timeline = @(Get-ProcessTimeline $trace)
$root = @($timeline | Where-Object { $_.Id -eq 100 })[0]
$cases.members = @(Get-ProcessLineage $timeline $root | ForEach-Object { "$($_.Id):$($_.Name)" })
$cases.helperEnded = (@($timeline | Where-Object { $_.Name -eq 'helper' })[0].Ended - $t0).TotalSeconds

# A process started after the root under a parent nobody held: the parent's
# start record was lost.
$queue.Add((Rec start 800 999 'orphan' 16))
Read-ProcessTrace $trace
$cases.lost = $null
try { $null = Get-ProcessLineage @(Get-ProcessTimeline $trace) $root } catch { $cases.lost = $_.Exception.Message }

$cases.malformed = @(
  foreach ($bad in @(
    [pscustomobject]@{ Kind = 'start'; Id = 0; ParentId = 1; Name = 'bad'; Time = $t0 },
    [pscustomobject]@{ Kind = 'start'; Id = 710; ParentId = 1; Name = 'no-time'; Time = $null },
    [pscustomobject]@{ Kind = 'begin'; Id = 711; ParentId = 1; Name = 'no-kind'; Time = $t0 },
    [pscustomobject]@{ Kind = 'stop'; Id = 712; ParentId = $null; Name = 'no-parent'; Time = $t0 }
  )) {
    $queue.Clear()
    $queue.Add($bad)
    try { Read-ProcessTrace $trace; 'accepted' } catch { $_.Exception.Message }
  }
)
$queue.Clear()

# A trace that never reports the canary cannot prove anything.
$silent = New-ProcessTrace -Read { } -StartCanary { [System.Diagnostics.Process]::Start($env:NODE_EXE, '-e 0') } -Close { }
$cases.silent = $null
try { Sync-ProcessTrace $silent 500 } catch { $cases.silent = $_.Exception.Message }
# Where the kernel trace does not exist, the trace refuses to start.
$cases.noTrace = $null
if (-not $IsWindows) { try { $null = Start-ProcessTrace } catch { $cases.noTrace = $_.Exception.Message } }
$cases | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.deepEqual(out.same, [true, false, false, false, true])
    assert.match(out.noStart ?? '', /start time of process 7 is unknown/)
    assert.deepEqual(out.members, [
      '100:installer',
      '200:mid',
      '400:gc',
      '500:great-grandchild',
      '600:helper',
    ])
    assert.equal(out.helperEnded, 14)
    assert.match(out.lost ?? '', /800 \(orphan\).*999.*record was lost/)
    assert.equal(out.malformed.length, 4)
    for (const message of out.malformed) assert.match(message, /malformed process trace record/)
    assert.match(out.silent ?? '', /start and exit of canary process \d+ within 500ms/)
    if (process.platform !== 'win32') assert.match(out.noTrace ?? '', /needs Windows/)
  },
)

test(
  'a recycled PID never names another process: reuse of a running-at-start or recorded parent, a stale record of a child PID, and a stale canary record fail closed (P1)',
  needsPwsh,
  () => {
    const out = runPs(
      lineageFns,
      fakeTrace +
        String.raw`
$cases = [ordered]@{}
# PID 200 ran when tracing began and exited; a middle child of the installer
# took PID 200 and its start record was lost. Its child 300 still runs.
$trace = New-FakeTrace @((Lst $PID 1 -100), (Lst 50 1 -100), (Lst 200 50 -100))
$queue.AddRange(@((Rec start 100 50 'installer' 1), (Rec stop 200 50 'old' 1.5), (Rec start 300 200 'gc' 3), (Rec stop 100 50 'installer' 4)))
$script:listing = @((Lst $PID 1 -100), (Lst 50 1 -100), (Lst 300 200 3))
$cases.existingReused = Get-Outcome (New-FakeLineage $trace 100 1)
# Without that exit, process 200 is the one that ran when tracing began and
# 300 is its child, not the installer's.
$trace = New-FakeTrace @((Lst $PID 1 -100), (Lst 50 1 -100), (Lst 200 50 -100))
$queue.AddRange(@((Rec start 100 50 'installer' 1), (Rec start 300 200 'gc' 3), (Rec stop 100 50 'installer' 4)))
$script:listing = @((Lst $PID 1 -100), (Lst 50 1 -100), (Lst 200 50 -100), (Lst 300 200 3))
$cases.existingRuns = Get-Outcome (New-FakeLineage $trace 100 1)
# The same with a recorded earlier holder of PID 200.
$trace = New-FakeTrace @((Lst $PID 1 -100), (Lst 50 1 -100))
$queue.AddRange(@((Rec start 200 50 'old' 0.5), (Rec start 100 50 'installer' 1), (Rec stop 200 50 'old' 1.5), (Rec start 300 200 'gc' 3), (Rec stop 100 50 'installer' 4)))
$script:listing = @((Lst $PID 1 -100), (Lst 50 1 -100), (Lst 300 200 3))
$cases.recordedReused = Get-Outcome (New-FakeLineage $trace 100 1)

# An unrelated process 300 started two seconds before the installer's own
# child 300, whose start record was lost.
$trace = New-FakeTrace @((Lst $PID 1 -100), (Lst 50 1 -100))
$queue.AddRange(@((Rec start 100 50 'installer' 1), (Rec start 300 50 'unrelated' 1.5), (Rec stop 300 50 'unrelated' 2), (Rec stop 100 50 'installer' 4)))
$script:listing = @((Lst $PID 1 -100), (Lst 50 1 -100), (Lst 300 100 3.5))
$cases.staleChild = Get-Outcome (New-FakeLineage $trace 100 1)
# Its exit record lost as well: the parent PID still tells them apart.
$trace = New-FakeTrace @((Lst $PID 1 -100), (Lst 50 1 -100))
$queue.AddRange(@((Rec start 100 50 'installer' 1), (Rec start 300 50 'unrelated' 1.5), (Rec stop 100 50 'installer' 4)))
$script:listing = @((Lst $PID 1 -100), (Lst 50 1 -100), (Lst 300 100 3.5))
$cases.staleChildNoExit = Get-Outcome (New-FakeLineage $trace 100 1)
# Both start records read: the running 300 is the installer's child.
$trace = New-FakeTrace @((Lst $PID 1 -100), (Lst 50 1 -100))
$queue.AddRange(@((Rec start 100 50 'installer' 1), (Rec start 300 50 'unrelated' 1.5), (Rec stop 300 50 'unrelated' 2), (Rec start 300 100 'child' 3.5), (Rec stop 100 50 'installer' 4)))
$script:listing = @((Lst $PID 1 -100), (Lst 50 1 -100), (Lst 300 100 3.5))
$cases.recordedChild = Get-Outcome (New-FakeLineage $trace 100 1)

# The canary takes the PID of an earlier child of this shell whose records
# were read; no record of the new canary arrives.
$staleCanary = [System.Collections.Generic.List[object]]::new()
$trace = New-ProcessTrace -Read { $staleCanary.ToArray(); $staleCanary.Clear() } -StartCanary { New-FakeCanary 4444 ([datetime]::UtcNow) } -Close { }
$now = [datetime]::UtcNow
$staleCanary.Add([pscustomobject]@{ Kind = 'start'; Id = 4444; ParentId = $PID; Name = 'old-child'; Time = $now.AddSeconds(-1) })
$staleCanary.Add([pscustomobject]@{ Kind = 'stop'; Id = 4444; ParentId = $PID; Name = 'old-child'; Time = $now.AddSeconds(-0.5) })
Read-ProcessTrace $trace
$cases.staleCanary = $null
try { Sync-ProcessTrace $trace 500 } catch { $cases.staleCanary = $_.Exception.Message }
# Its start arrives but not its exit, or it arrives under another parent.
$trace.StartCanary = {
  $started = [datetime]::UtcNow
  $staleCanary.Add([pscustomobject]@{ Kind = 'start'; Id = 4445; ParentId = $PID; Name = 'canary'; Time = $started })
  New-FakeCanary 4445 $started
}
$cases.noExit = $null
try { Sync-ProcessTrace $trace 500 } catch { $cases.noExit = $_.Exception.Message }
$trace.StartCanary = {
  $started = [datetime]::UtcNow
  $staleCanary.Add([pscustomobject]@{ Kind = 'start'; Id = 4446; ParentId = 1; Name = 'canary'; Time = $started })
  $staleCanary.Add([pscustomobject]@{ Kind = 'stop'; Id = 4446; ParentId = 1; Name = 'canary'; Time = $started.AddMilliseconds(5) })
  New-FakeCanary 4446 $started
}
$cases.otherParent = $null
try { Sync-ProcessTrace $trace 500 } catch { $cases.otherParent = $_.Exception.Message }
$cases | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.match(
      out.existingReused,
      /^error: process 300 \(gc\) started under process 200, which was not running then.*record was lost/,
    )
    assert.equal(out.existingRuns, 'survivors: ')
    assert.match(
      out.recordedReused,
      /^error: process 300 \(gc\) started under process 200, which was not running then/,
    )
    assert.match(
      out.staleChild,
      /^error: process 300, started at .* under process 100, has no start record/,
    )
    assert.match(
      out.staleChildNoExit,
      /^error: process 300, started at .* under process 100, has no start record/,
    )
    assert.equal(out.recordedChild, 'survivors: 300')
    assert.match(out.staleCanary ?? '', /start and exit of canary process 4444 within 500ms/)
    assert.match(out.noExit ?? '', /start and exit of canary process 4445 within 500ms/)
    assert.match(out.otherParent ?? '', /start and exit of canary process 4446 within 500ms/)
  },
)

test(
  'PID reuse, one lost start or exit record and any arrival order never hide a running member: each case names it or fails (P1)',
  needsPwsh,
  () => {
    const out = runPs(
      lineageFns,
      fakeTrace +
        String.raw`
# The world: the installer 100 (under 50) starts a middle child M, which
# starts C and exits; the installer exits too, and C still runs. M may take
# the PID of an earlier process X (recorded, or running when tracing began)
# that started D, which still runs; C may take the PID of an earlier
# unrelated process U. Then at most one record is lost (or U's exit and C's
# start together), and the records arrive in time order, reversed, shuffled,
# or with M's and C's records only during the barrier.
$rng = [System.Random]::new(20261130)
$results = [System.Collections.Generic.List[object]]::new()
foreach ($x in 'none', 'recorded', 'existing') {
  foreach ($u in $false, $true) {
    $losses = @('', 'rStart', 'mStart', 'mStop', 'cStart')
    if ($x -ne 'none') { $losses += @('xStop', 'dStart') }
    if ($x -eq 'recorded') { $losses += 'xStart' }
    if ($u) { $losses += @('uStart', 'uStop', 'uStop+cStart') }
    foreach ($loss in $losses) {
      foreach ($order in 'time', 'reversed', 'shuffled', 'late') {
        $m = if ($x -eq 'none') { 210 } else { 200 }
        $existing = @((Lst $PID 1 -100), (Lst 50 1 -100))
        if ($x -eq 'existing') { $existing += (Lst 200 50 -30) }
        $records = [ordered]@{}
        if ($x -eq 'recorded') { $records.xStart = Rec start 200 50 'x' 0.5 }
        $records.rStart = Rec start 100 50 'installer' 1
        if ($x -ne 'none') {
          $records.dStart = Rec start 400 200 'd' 1.2
          $records.xStop = Rec stop 200 50 'x' 1.5
        }
        if ($u) {
          $records.uStart = Rec start 300 50 'u' 1.3
          $records.uStop = Rec stop 300 50 'u' 1.8
        }
        $records.mStart = Rec start $m 100 'mid' 2
        $records.cStart = Rec start 300 $m 'c' 2.5
        $records.mStop = Rec stop $m 100 'mid' 3
        $records.rStop = Rec stop 100 50 'installer' 4
        foreach ($lost in $loss -split '\+') { if ($lost) { $records.Remove($lost) } }
        $trace = New-FakeTrace $existing
        $arriving = @($records.Values)
        if ($order -eq 'reversed') { [array]::Reverse($arriving) }
        if ($order -eq 'shuffled') { $arriving = @($arriving | Sort-Object { $rng.Next() }) }
        if ($order -eq 'late') {
          $held = @($arriving | Where-Object { $_.Name -in 'mid', 'c' })
          [array]::Reverse($held)
          $late.AddRange($held)
          $arriving = @($arriving | Where-Object { $_.Name -notin 'mid', 'c' })
        }
        $queue.AddRange($arriving)
        $script:listing = @($existing | Where-Object { $_.Id -ne 200 }) + @((Lst 300 $m 2.5))
        if ($x -ne 'none') { $script:listing += (Lst 400 200 1.2) }
        $results.Add([pscustomobject]@{ case = "x=$x u=$u lost=$loss order=$order"; loss = $loss; outcome = Get-Outcome (New-FakeLineage $trace 100 1) })
      }
    }
  }
}
@{ results = $results } | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.ok(out.results.length > 100, `too few cases: ${out.results.length}`)
    for (const { case: name, loss, outcome } of out.results) {
      if (loss === '') {
        assert.equal(outcome, 'survivors: 300', name)
      } else {
        assert.ok(
          outcome.startsWith('error: ') || outcome.split(': ')[1].split(',').includes('300'),
          `${name}: ${outcome}`,
        )
      }
    }
    // A lost start of the middle child or of a running process is always found.
    for (const { case: name, loss, outcome } of out.results) {
      if (['mStart', 'cStart', 'dStart', 'uStop+cStart'].includes(loss)) {
        assert.match(outcome, /^error: .*(record was lost|has no start record)/, name)
      }
    }
  },
)

// Node scripts standing in for an installer and what it starts. Each writes a
// marker named after its PID with the parent that started it and its start
// time and, unless G6_LOSE names its role, a start record: the injected
// stand-in for Win32_ProcessStartTrace, which macOS and Linux do not have. The
// parent is the process that started it (G6_PARENT), as Windows reports it,
// even when that parent has already exited.
function writeLineageScripts(dir) {
  const lib = `const fs=require('fs'),path=require('path'),cp=require('child_process');
function recFor(id,parent,role){const created=Date.now(),marker=path.join(process.env.G6_DIR,id+'.proc');
fs.writeFileSync(marker+'.tmp',JSON.stringify({ParentId:parent,Created:created}));fs.renameSync(marker+'.tmp',marker);
if(process.env.G6_LOSE!==role)fs.appendFileSync(process.env.G6_START_LOG,JSON.stringify({Id:id,ParentId:parent,Name:role,Created:created})+'\\n')}
function rec(role){recFor(process.pid,Number(process.env.G6_PARENT||process.ppid),role)}
function start(exe,args,opts={}){return cp.spawn(exe,args,{stdio:'ignore',windowsHide:true,env:{...process.env,G6_PARENT:String(process.pid)},...opts})}
function script(name){return path.join(process.env.G6_DIR,name)}
function note(name,value){fs.writeFileSync(path.join(process.env.G6_DIR,name),String(value))}
`
  const files = {
    'canary.cjs': `rec('canary')`,
    'quick.cjs': `rec('quick');setTimeout(()=>process.exit(4),200)`,
    // installer <tag> <exit|stay> [delay ms]: starts the middle child after the delay.
    'installer.cjs': `rec('installer');setTimeout(()=>start(process.execPath,[script('mid.cjs'),...process.argv.slice(2,4)]),Number(process.argv[4]||0));setTimeout(()=>{},60000)`,
    // mid <tag> <exit|stay>: starts a detached grandchild, then exits at once or stays.
    'mid.cjs': `rec('mid');const g=start(process.execPath,[script('gc.cjs'),process.argv[2]],{detached:true});g.unref();note(process.argv[2]+'.mid.pid',process.pid);if(process.argv[3]==='exit')process.exit(0);setTimeout(()=>{},60000)`,
    'gc.cjs': `rec('gc');note(process.argv[2]+'.gc.pid',process.pid);setTimeout(()=>{},60000)`,
    // The installer starts the app (a shell, another image; its record is
    // written for it) that waits on a child of its own, and a stray helper.
    'installer-app.cjs': `rec('installer');const env={...process.env};delete env.G6_PARENT;
const app=process.platform==='win32'
?start(process.env.G6_APP_EXE,['/d /s /c ""'+process.execPath+'" "'+script('gc.cjs')+'" webview"'],{env,windowsVerbatimArguments:true})
:start(process.env.G6_APP_EXE,['-c','"$0" "$1" webview & wait',process.execPath,script('gc.cjs')],{env});
recFor(app.pid,process.pid,'app');note('app.pid',app.pid);start(process.execPath,[script('gc.cjs'),'stray']);setTimeout(()=>{},60000)`,
  }
  for (const [name, body] of Object.entries(files)) writeFileSync(join(dir, name), lib + body)
}

// The machine, as far as the trace and the process listing go, is this shell
// and the processes the test starts, each named by its PID and start time.
// Exit records are emulated: a test process whose start was read is reported
// ended once a listing no longer shows it.
const testTrace = String.raw`
$env:G6_DIR = $env:LINEAGE_DIR
$env:G6_START_LOG = Join-Path $env:LINEAGE_DIR 'starts.jsonl'
$null = New-Item -ItemType File -Force -Path $env:G6_START_LOG
$tolerance = [TimeSpan]::FromSeconds(3)
$realParentMap = (Get-Item Function:\Get-ProcessParentMap).ScriptBlock
function Get-TestMarks {
  foreach ($marker in Get-ChildItem -LiteralPath $env:G6_DIR -Filter '*.proc') {
    $mark = Get-Content -Raw -LiteralPath $marker.FullName | ConvertFrom-Json
    [pscustomobject]@{ Id = [int]$marker.BaseName; ParentId = [int]$mark.ParentId; Started = [datetime]::UnixEpoch.AddMilliseconds($mark.Created) }
  }
}
# A test process keeps the parent that started it, as Windows reports it.
function Get-ProcessParentMap {
  $marks = @{}
  foreach ($mark in Get-TestMarks) { $marks[$mark.Id] = $mark }
  foreach ($listed in & $realParentMap) {
    if ($listed.Id -eq $PID) { $listed; continue }
    $mark = $marks[$listed.Id]
    if ($mark -and (Test-SameProcess ([pscustomobject]@{ Id = $mark.Id; Started = $mark.Started }) $listed $tolerance)) {
      [pscustomobject]@{ Id = $listed.Id; ParentId = $mark.ParentId; Started = $listed.Started }
    }
  }
}
$readState = @{ Lines = 0; Running = @{} }
function New-TestTrace {
  New-ProcessTrace -Read {
    $lines = [IO.File]::ReadAllText($env:G6_START_LOG).Split([char]10)
    for ($i = $readState.Lines; $i -lt $lines.Count - 1; $i++) {
      $start = $lines[$i] | ConvertFrom-Json
      $record = [pscustomobject]@{ Kind = 'start'; Id = [int]$start.Id; ParentId = [int]$start.ParentId; Name = $start.Name; Time = [datetime]::UnixEpoch.AddMilliseconds($start.Created) }
      $readState.Running[$record.Id] = $record
      $record
    }
    $readState.Lines = [Math]::Max($readState.Lines, $lines.Count - 1)
    $listed = @{}
    foreach ($process in & $realParentMap) { $listed[$process.Id] = $process }
    $seen = [datetime]::UtcNow
    foreach ($record in @($readState.Running.Values)) {
      $process = $listed[$record.Id]
      if (-not $process -or -not (Test-SameProcess ([pscustomobject]@{ Id = $process.Id; Started = $process.Started }) ([pscustomobject]@{ Id = $record.Id; Started = $record.Time }) $tolerance)) {
        $readState.Running.Remove($record.Id)
        [pscustomobject]@{ Kind = 'stop'; Id = $record.Id; ParentId = $record.ParentId; Name = $record.Name; Time = $seen }
      }
    }
  } -StartCanary { [System.Diagnostics.Process]::Start($env:NODE_EXE, (Join-Path $env:G6_DIR 'canary.cjs')) } -Close { }
}
# A test process by its marker: the same PID with another start time is not it.
function Open-TestProcess([int]$id) {
  $mark = @(Get-TestMarks | Where-Object { $_.Id -eq $id })
  if ($mark.Count -ne 1) { throw "no marker of test process $id" }
  Open-ListedProcess ([pscustomobject]@{ Id = $id; Started = $mark[0].Started }) $tolerance
}
function Test-Alive([int]$id) {
  $proc = Open-TestProcess $id
  if (-not $proc) { return $false }
  $proc.Dispose()
  return $true
}
function Read-Pid([string]$name) {
  $path = Join-Path $env:G6_DIR $name
  for ($i = 0; $i -lt 150 -and -not (Test-Path -LiteralPath $path); $i++) { Start-Sleep -Milliseconds 100 }
  [int](Get-Content -Raw -LiteralPath $path)
}
function Wait-Gone([int]$id) { for ($i = 0; $i -lt 100 -and (Test-Alive $id); $i++) { Start-Sleep -Milliseconds 100 } }
function Start-Node([string[]]$arguments) {
  $p = Start-Process -FilePath $env:NODE_EXE -ArgumentList $arguments -PassThru -NoNewWindow
  $null = $p.Handle
  $p
}
# Kills what the test started and still runs, each only when it is the
# process its marker names, never a process that took its PID.
function Remove-TestProcesses {
  foreach ($mark in @(Get-TestMarks)) {
    $proc = Open-TestProcess $mark.Id
    if (-not $proc) { continue }
    try { $proc.Kill() } finally { $proc.Dispose() }
  }
}
`

test(
  'the test cleanup kills a test process only when its PID and start time match its marker (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-cleanup-'))
    try {
      const out = runPs(
        lineageFns,
        testTrace +
          String.raw`
$cases = [ordered]@{}
$other = Start-Node @('-e', 'setTimeout(()=>{},30000)')
try {
  Start-Sleep -Milliseconds 300
  $marker = Join-Path $env:G6_DIR "$($other.Id).proc"
  $otherStarted = [DateTimeOffset]::new($other.StartTime.ToUniversalTime()).ToUnixTimeMilliseconds()
  # A test process that held this PID ten seconds before it.
  Set-Content -LiteralPath $marker -Value (@{ ParentId = $PID; Created = $otherStarted - 10000 } | ConvertTo-Json -Compress)
  Remove-TestProcesses
  $cases.recycledKilled = $other.WaitForExit(1000)
  Set-Content -LiteralPath $marker -Value (@{ ParentId = $PID; Created = $otherStarted } | ConvertTo-Json -Compress)
  Remove-TestProcesses
  $cases.ownKilled = $other.WaitForExit(5000)
} finally {
  if (-not $other.HasExited) { $other.Kill() }
}
$cases | ConvertTo-Json -Compress
`,
        { LINEAGE_DIR: dir },
      )
      assert.equal(out.recycledKilled, false, 'a process that took a test PID must not be killed')
      assert.equal(out.ownKilled, true)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },
)

test(
  'a grandchild whose parent started and exited before the first look, or between two looks, is killed and verified before installer-killed; lost records fail closed (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-lineage-'))
    writeLineageScripts(dir)
    try {
      const out = runPs(
        lineageFns,
        testTrace +
          String.raw`
$cases = [ordered]@{}
try {
  $trace = New-TestTrace
  $installerJs = Join-Path $env:G6_DIR 'installer.cjs'

  # Before the first look: nothing looks at the installer until the middle
  # child has started the grandchild and exited.
  $installer = Start-Node @($installerJs, 'first', 'exit')
  $gc = Read-Pid 'first.gc.pid'
  $mid = Read-Pid 'first.mid.pid'
  Wait-Gone $mid
  $midGoneFirst = -not (Test-Alive $mid)
  $lineage = New-ProcessLineage $trace $installer
  $failure = $null
  $tracked = @()
  try { $tracked = @((Stop-InstallerLineage $lineage 10000).Processes) } catch { $failure = $_.Exception.Message }
  $cases.first = @{
    midGoneFirst = $midGoneFirst; failure = $failure; trackedGc = $tracked -contains $gc
    trackedMid = $tracked -contains $mid; gcAlive = (Test-Alive $gc); installerExited = $installer.HasExited
  }

  # Between two looks 2 s apart: the middle child starts after 700 ms and
  # exits at once. Every look reads the records first, the successful one too.
  $installer = Start-Node @($installerJs, 'between', 'exit', '700')
  $lineage = New-ProcessLineage $trace $installer
  $sequence = [System.Collections.Generic.List[string]]::new()
  $innerRead = $trace.Read
  $trace.Read = { $sequence.Add('read'); & $innerRead }.GetNewClosure()
  $gcFile = Join-Path $env:G6_DIR 'between.gc.pid'
  $midFile = Join-Path $env:G6_DIR 'between.mid.pid'
  $ready = Wait-InstallerState $lineage 15000 2000 {
    $sequence.Add('look')
    if ((Test-Path -LiteralPath $gcFile) -and (Test-Path -LiteralPath $midFile) -and
        -not (Test-Alive ([int](Get-Content -Raw -LiteralPath $midFile)))) {
      [int](Get-Content -Raw -LiteralPath $gcFile)
    }
  }
  $trace.Read = $innerRead
  $failure = $null
  $tracked = @()
  try { $tracked = @((Stop-InstallerLineage $lineage 10000).Processes) } catch { $failure = $_.Exception.Message }
  $cases.between = @{
    looks = @($sequence | Where-Object { $_ -eq 'look' }).Count; lastTwo = @($sequence)[-2..-1]
    failure = $failure; trackedGc = $tracked -contains $ready; gcAlive = (Test-Alive $ready)
  }

  # The middle child's record is lost: its child cannot be placed.
  $env:G6_LOSE = 'mid'
  $installer = Start-Node @($installerJs, 'lostmid', 'exit')
  $env:G6_LOSE = $null
  $gc = Read-Pid 'lostmid.gc.pid'
  Wait-Gone (Read-Pid 'lostmid.mid.pid')
  $failure = $null
  try { $null = Stop-InstallerLineage (New-ProcessLineage $trace $installer) 5000 } catch { $failure = $_.Exception.Message }
  $cases.lostMid = @{ failure = $failure }
  Remove-TestProcesses

  # The grandchild's record is lost while it runs under a live member.
  $env:G6_LOSE = 'gc'
  $installer = Start-Node @($installerJs, 'lostgc', 'stay')
  $env:G6_LOSE = $null
  $gc = Read-Pid 'lostgc.gc.pid'
  $failure = $null
  try { $null = Stop-InstallerLineage (New-ProcessLineage $trace $installer) 5000 } catch { $failure = $_.Exception.Message }
  $cases.lostGc = @{ failure = $failure; gc = $gc }
  Remove-TestProcesses

  # A root without its own record cannot be tracked.
  $bare = Start-Node @('-e', 'setTimeout(()=>{},60000)')
  $failure = $null
  try { $null = Stop-InstallerLineage (New-ProcessLineage $trace $bare) 3000 } catch { $failure = $_.Exception.Message }
  $cases.bareRoot = $failure
  $bare.Kill($true)

  # The wait ends with $null when the installer exits first or the deadline passes.
  $quick = Start-Node @('-e', 'process.exit(0)')
  $cases.exited = Wait-InstallerState (New-ProcessLineage $trace $quick) 15000 100 { $null }
  $slow = Start-Node @('-e', 'setTimeout(()=>{},60000)')
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $cases.timedOut = Wait-InstallerState (New-ProcessLineage $trace $slow) 600 100 { $null }
  $cases.timeoutMs = $clock.ElapsedMilliseconds
  $slow.Kill($true)
} finally {
  Remove-TestProcesses
}
$cases | ConvertTo-Json -Compress -Depth 4
`,
        { LINEAGE_DIR: dir },
      )
      assert.equal(out.first.midGoneFirst, true, 'the middle child must exit before the first look')
      assert.equal(out.first.failure, null)
      assert.equal(out.first.trackedMid, true)
      assert.equal(out.first.trackedGc, true, 'the orphaned grandchild must be in the lineage')
      assert.equal(
        out.first.gcAlive,
        false,
        'installer-killed must never be reached with the grandchild alive',
      )
      assert.equal(out.first.installerExited, true)

      assert.ok(
        out.between.looks >= 2,
        `the orphan must appear between looks: ${out.between.looks}`,
      )
      assert.deepEqual(out.between.lastTwo, ['read', 'look'])
      assert.equal(out.between.failure, null)
      assert.equal(out.between.trackedGc, true)
      assert.equal(out.between.gcAlive, false)

      assert.match(out.lostMid.failure ?? '', /which was not running then.*record was lost/)
      assert.match(
        out.lostGc.failure ?? '',
        new RegExp(`process ${out.lostGc.gc},.*has no start record`),
      )
      assert.match(out.bareRoot ?? '', /has 0 matching start records/)
      assert.equal(out.exited, null)
      assert.equal(out.timedOut, null)
      assert.ok(out.timeoutMs < 600 + 5000, `deadline overrun: ${out.timeoutMs}ms`)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },
)

test(
  'kill-installer counts only an installer that was still running and ended by the kill; one that ended on its own fails (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-crash-'))
    writeLineageScripts(dir)
    try {
      const out = runPs(
        lineageFns,
        testTrace +
          String.raw`
$cases = [ordered]@{}
try {
  $trace = New-TestTrace
  $installer = Start-Node @((Join-Path $env:G6_DIR 'installer.cjs'), 'crash', 'stay')
  $gc = Read-Pid 'crash.gc.pid'
  $mid = Read-Pid 'crash.mid.pid'
  $failure = $null
  $tracked = @()
  try { $tracked = @(Stop-InstallerAsCrash (New-ProcessLineage $trace $installer) 10000) } catch { $failure = $_.Exception.Message }
  $cases.killed = @{
    failure = $failure; tracked = ($tracked -contains $gc) -and ($tracked -contains $mid) -and ($tracked -contains $installer.Id)
    gcAlive = (Test-Alive $gc); midAlive = (Test-Alive $mid)
  }

  # The installer ends on its own while the first barrier runs: nothing kills it.
  $quick = Start-Node @((Join-Path $env:G6_DIR 'quick.cjs'))
  $lineage = New-ProcessLineage $trace $quick
  $innerCanary = $trace.StartCanary
  $trace.StartCanary = { $null = $quick.WaitForExit(10000); & $innerCanary }.GetNewClosure()
  $cases.ownExit = $null
  try { $null = Stop-InstallerAsCrash $lineage 10000 } catch { $cases.ownExit = $_.Exception.Message }
  $trace.StartCanary = $innerCanary
} finally {
  Remove-TestProcesses
}
$cases | ConvertTo-Json -Compress -Depth 4
`,
        { LINEAGE_DIR: dir },
      )
      assert.equal(out.killed.failure, null)
      assert.equal(out.killed.tracked, true)
      assert.equal(out.killed.gcAlive, false)
      assert.equal(out.killed.midAlive, false)
      assert.match(out.ownExit ?? '', /ended on its own \(exit code 4\) before it was killed/)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },
)

test(
  'only the allowed app image and what it started may outlive the installer; with the app stopped nothing may (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-allow-'))
    writeLineageScripts(dir)
    const appExe =
      process.platform === 'win32'
        ? process.env.ComSpec || 'C:\\Windows\\System32\\cmd.exe'
        : realpathSync('/bin/bash')
    try {
      const out = runPs(
        lineageFns,
        testTrace +
          String.raw`
$cases = [ordered]@{}
try {
  $trace = New-TestTrace
  $installer = Start-Node @((Join-Path $env:G6_DIR 'installer-app.cjs'))
  $app = Read-Pid 'app.pid'
  $webview = Read-Pid 'webview.gc.pid'
  $stray = Read-Pid 'stray.gc.pid'
  $lineage = New-ProcessLineage $trace $installer
  # The installer itself ends; what it started runs on.
  $installer.Kill()
  $null = $installer.WaitForExit(5000)
  $cases.stray = $null
  try { Wait-LineageEnded $lineage 1000 @($env:G6_APP_EXE) } catch { $cases.stray = $_.Exception.Message }
  $strayProcess = Open-TestProcess $stray
  $strayProcess.Kill()
  $null = $strayProcess.WaitForExit(5000)
  $strayProcess.Dispose()
  Wait-Gone $stray
  $cases.allowed = $null
  try { Wait-LineageEnded $lineage 1000 @($env:G6_APP_EXE) } catch { $cases.allowed = $_.Exception.Message }
  $cases.strict = $null
  try { Wait-LineageEnded $lineage 1000 } catch { $cases.strict = $_.Exception.Message }
  $cases.tracked = @((Stop-InstallerLineage $lineage 10000).Processes)
  $cases.appAlive = Test-Alive $app
  $cases.webviewAlive = Test-Alive $webview
  $cases.ids = @{ app = $app; webview = $webview; stray = $stray }
} finally {
  Remove-TestProcesses
}
$cases | ConvertTo-Json -Compress -Depth 4
`,
        { LINEAGE_DIR: dir, G6_APP_EXE: appExe },
      )
      const { app, webview, stray } = out.ids
      assert.match(out.stray ?? '', new RegExp(`\\b${stray} \\(gc\\)`))
      assert.doesNotMatch(out.stray, new RegExp(`\\b(${app}|${webview}) \\(`))
      assert.equal(out.allowed, null, 'the allowed app and its children may run on')
      assert.match(out.strict ?? '', new RegExp(`\\b${app} \\(app\\)`))
      assert.match(out.strict, new RegExp(`\\b${webview} \\(gc\\)`))
      assert.ok(out.tracked.includes(app) && out.tracked.includes(webview))
      assert.equal(out.appAlive, false)
      assert.equal(out.webviewAlive, false)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },
)

test(
  'Wait-InstallerExit kills every process started under the installer on timeout, verifies nothing survived, and fails (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-inst-'))
    writeLineageScripts(dir)
    try {
      const out = runPs(
        [...lineageFns, 'Stop-ProcessTree'],
        testTrace +
          String.raw`
$cases = [ordered]@{}
try {
  $trace = New-TestTrace
  $installer = Start-Node @((Join-Path $env:G6_DIR 'installer.cjs'), 'slow', 'stay')
  $gc = Read-Pid 'slow.gc.pid'
  $mid = Read-Pid 'slow.mid.pid'
  $ticks = [System.Collections.Generic.List[int]]::new()
  $cases.failure = $null
  try { Wait-InstallerExit (New-ProcessLineage $trace $installer) 1500 'the installer' { $ticks.Add(1) } } catch { $cases.failure = $_.Exception.Message }
  $cases.installerExited = $installer.HasExited
  $cases.midAlive = Test-Alive $mid
  $cases.gcAlive = Test-Alive $gc
  $cases.ticks = $ticks.Count
  $cases.killedIds = @($installer.Id, $mid, $gc)

  $quick = Start-Node @((Join-Path $env:G6_DIR 'quick.cjs'))
  Wait-InstallerExit (New-ProcessLineage $trace $quick) 30000 'the quick installer' $null
  $cases.quickExit = $quick.ExitCode
} finally {
  Remove-TestProcesses
}

# Stop-ProcessTree, still used for bounded helper commands, names a member
# that does not die instead of counting it as stopped.
function Update-ProcessTree($tree) { }
$stubborn = [pscustomobject]@{ Id = 4242; HasExited = $false }
$stubborn | Add-Member ScriptMethod Kill { param($all) }
$stubborn | Add-Member ScriptMethod WaitForExit { param($ms) $false }
$fakeTree = @{ Root = $stubborn; Members = @{ 4242 = @{ Process = $stubborn; Started = [datetime]::Now } } }
$cases.survivor = $null
try { Stop-ProcessTree $fakeTree 300 } catch { $cases.survivor = $_.Exception.Message }
$cases | ConvertTo-Json -Compress
`,
        { LINEAGE_DIR: dir },
      )
      assert.match(out.failure ?? '', /the installer did not end within 1500ms/)
      assert.match(out.failure, /installer processes killed: /)
      // The processes the installer was waiting on are named for diagnosis.
      for (const id of out.killedIds) assert.match(out.failure, new RegExp(`\\b${id} \\(`))
      assert.equal(out.installerExited, true)
      assert.equal(out.midAlive, false, 'the installer child must be killed')
      assert.equal(out.gcAlive, false, 'the installer grandchild must be killed')
      assert.ok(out.ticks > 0, 'the caller must get a tick to answer dialogs')
      assert.equal(out.quickExit, 4)
      assert.match(out.survivor ?? '', /4242.*still running/)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },
)

test('the run traces processes before the installer can start, finds the installer by start time, kills it as a crash, and passes only after every installer lineage ended (P1)', () => {
  const traceStarted = winDesktop.indexOf('$processTrace = Start-ProcessTrace')
  const updateTriggered = winDesktop.indexOf(
    "& node (Join-Path $here 'probe.mjs') update --port $Port --version $ToVersion",
  )
  const searchFrom = winDesktop.indexOf('$installerSearchFrom = [datetime]::UtcNow')
  assert.ok(traceStarted > 0 && traceStarted < searchFrom && searchFrom < updateTriggered)
  assert.match(winDesktop, /StartTime\.ToUniversalTime\(\) -ge \$installerSearchFrom/)
  assert.doesNotMatch(winDesktop, /installersBefore/)
  const start = winDesktop.slice(
    winDesktop.indexOf('function Start-ProcessTrace'),
    winDesktop.indexOf('function Close-ProcessTrace'),
  )
  assert.match(start, /IsAdmin/)
  assert.match(start, /Register-CimIndicationEvent\s+-ClassName\s+Win32_ProcessStartTrace\b/)
  assert.match(start, /Register-CimIndicationEvent\s+-ClassName\s+Win32_ProcessStopTrace\b/)

  const killStart = winDesktop.indexOf("if ($Fault -eq 'kill-installer' -and $installer)")
  const killBody = winDesktop.slice(
    killStart,
    winDesktop.indexOf("} elseif ($Fault -eq 'block-start'", killStart),
  )
  const kill = killBody.indexOf('Stop-InstallerAsCrash $installerLineage')
  assert.ok(kill > 0 && kill < killBody.indexOf("Step 'installer-killed'"))
  assert.doesNotMatch(winDesktop, /New-ProcessTree\s+\$installer\b/)
  assert.doesNotMatch(winDesktop, /Stop-ProcessTree(Status)?\s+\$installer/)

  // Each installer that ended is checked with only the app allowed.
  assert.equal(
    winDesktop.match(
      /Step 'installer-ended'[^\n]*\n[^\n]*\n\s*Assert-LineageEnded \$installerLineage \d+ '[^']+' @\(\(Exe\)\)/g,
    )?.length,
    2,
  )
  const passed = winDesktop.indexOf('$result.passed = $true')
  const gate = winDesktop.lastIndexOf('foreach ($tracked in $trackedLineages)', passed)
  assert.ok(
    gate > 0 && /Assert-LineageEnded \$tracked\.Lineage/.test(winDesktop.slice(gate, passed)),
  )
})

// The body of one fault's branch after the installer started.
function faultBranch(head, next) {
  const start = winDesktop.indexOf(head)
  assert.ok(start > 0, head)
  return winDesktop.slice(start, winDesktop.indexOf(next, start + head.length))
}

test('win-desktop.ps1 lock-file presses nothing and fails an installer that waits for an answer', () => {
  // run 46551440580: the posted OK never closed the installer's message box,
  // which then held the update for 10 minutes
  assert.doesNotMatch(winDesktop, /PostMessage|SendMessage\(h, 0x0111|\.Answer\(/)
  const branch = faultBranch('  } elseif ($installer) {', '  RestoreStartBlock\n')
  assert.match(branch, /\$installerLimit = 180000/)
  assert.match(
    branch,
    /\[MigrationDialogs\]::Find\(\$installer\.Id, 'The installed version stays\.'\)/,
  )
  assert.match(
    winDesktop,
    /if \(\$noticed\.Count -eq 0\) \{ Fail 'the installer did not say it kept the installed version' \}/,
  )
})

test('win-desktop.ps1 block-start denies running the new exe once it is staged and fails when the new version runs anyway', () => {
  // run 46551440580: with an IFEO debugger in both registry views the
  // installer still started the new app
  assert.doesNotMatch(winDesktop, /Image File Execution Options|ifeo/i)
  const branch = faultBranch(
    "  } elseif ($Fault -eq 'block-start' -and $installer) {",
    '  } elseif ($installer) {',
  )
  const staged = branch.indexOf('.previous')
  const closed = branch.indexOf("[IO.File]::Open($newExe, 'Open', 'Read', 'None')")
  const block = branch.indexOf('Block-Start $newExe')
  assert.ok(staged > 0 && staged < closed && closed < block, 'block only a staged, closed exe')
  // ExeVersion may read 0.13 for 0.13.0
  assert.match(branch, /\(\(ExeVersion\) -replace '\(\\\.0\)\+\$', ''\) -eq \$toShort/)
  assert.match(branch, /\$script:newVersionRan = \$true/)
  assert.match(
    branch,
    /if \(\$script:newVersionRan\) \{ Fail 'block-start did not block the new SeuOffice\.exe launch' \}/,
  )
  const blockFn = winDesktop.slice(
    winDesktop.indexOf('function Block-Start'),
    winDesktop.indexOf('function RestoreStartBlock'),
  )
  assert.match(blockFn, /'S-1-1-0'\), 'ExecuteFile', 'Deny'\)/)
})

test(
  'the installed version reads exactly: only the fourth ".0" a Windows version adds is dropped, never a release patch 0 (run 46547640609)',
  needsPwsh,
  () => {
    const out = runPs(
      ['ReleaseVersion', 'ExeVersion', 'UninstallKeyMatches'],
      String.raw`
function Exe { 'C:\SeuOffice\SeuOffice.exe' }
function Test-Path { $true }
function Get-Item { [pscustomobject]@{ VersionInfo = [pscustomobject]@{ ProductVersion = $script:product } } }
function Get-ChildItem { [pscustomobject]@{ PSPath = 'key'; PSChildName = 'SeuOffice' } }
function Get-ItemProperty { [pscustomobject]@{ DisplayName = 'SeuOffice'; DisplayVersion = $script:display } }
$exe = [ordered]@{}
# Tauri writes the release version itself, Electron the release plus ".0"
foreach ($v in @('0.13.0', '0.13.1', '0.12.61.0', '0.12.0.0', '0.13.0.1')) { $script:product = $v; $exe[$v] = ExeVersion }
$key = [ordered]@{}
foreach ($v in @('0.13.0', '0.12.61', '0.12.61.0')) {
  $script:display = $v
  $key[$v] = [ordered]@{ exact = (UninstallKeyMatches ($v -replace '^(\d+\.\d+\.\d+)\.0$', '$1')); short = (UninstallKeyMatches '0.13'); other = (UninstallKeyMatches '0.12.6') }
}
@{ exe = $exe; key = $key } | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.deepEqual(out.exe, {
      '0.13.0': '0.13.0',
      '0.13.1': '0.13.1',
      '0.12.61.0': '0.12.61',
      '0.12.0.0': '0.12.0',
      '0.13.0.1': '0.13.0.1',
    })
    for (const [display, matches] of Object.entries(out.key)) {
      assert.deepEqual(matches, { exact: true, short: false, other: false }, display)
    }
  },
)

test(
  'a press clicks through Invoke, or through Expand on a collapsed popup button WebView2 gives no Invoke, and never re-presses an expanded one (run 46559823181)',
  needsPwsh,
  () => {
    const out = runPs(
      ['UiPress'],
      String.raw`
# Stand-ins for the UI Automation types the function names; the real ones
# load only on Windows.
Add-Type -TypeDefinition @'
using System.Collections.Generic;
namespace System.Windows.Automation {
  public enum ExpandCollapseState { Collapsed, Expanded, PartiallyExpanded, LeafNode }
  public class AutomationPattern { public string Id; public AutomationPattern(string id) { Id = id; } }
  public class InvokePattern {
    public static readonly AutomationPattern Pattern = new AutomationPattern("Invoke");
    public List<string> Log;
    public void Invoke() { Log.Add("Invoke"); }
  }
  public struct ExpandCollapseInfo { public ExpandCollapseState ExpandCollapseState; }
  public class ExpandCollapsePattern {
    public static readonly AutomationPattern Pattern = new AutomationPattern("ExpandCollapse");
    public List<string> Log;
    public ExpandCollapseInfo Current;
    public void Expand() { Log.Add("Expand"); }
  }
}
public class FakeNodeInfo { public string Name; }
public class FakeNode {
  public FakeNodeInfo Current = new FakeNodeInfo { Name = "Settings" };
  public List<string> Log = new List<string>();
  public bool Invoke;
  public System.Windows.Automation.ExpandCollapseState? Expand;
  public bool TryGetCurrentPattern(System.Windows.Automation.AutomationPattern p, out object pattern) {
    pattern = null;
    if (p.Id == "Invoke" && Invoke) pattern = new System.Windows.Automation.InvokePattern { Log = Log };
    if (p.Id == "ExpandCollapse" && Expand.HasValue) {
      var e = new System.Windows.Automation.ExpandCollapsePattern { Log = Log };
      e.Current.ExpandCollapseState = Expand.Value;
      pattern = e;
    }
    return pattern != null;
  }
}
'@
$cases = [ordered]@{
  button = [FakeNode]@{ Invoke = $true }
  both = [FakeNode]@{ Invoke = $true; Expand = 'Collapsed' }
  popupClosed = [FakeNode]@{ Expand = 'Collapsed' }
  popupOpen = [FakeNode]@{ Expand = 'Expanded' }
  neither = [FakeNode]@{}
}
$result = [ordered]@{}
foreach ($name in $cases.Keys) {
  $node = $cases[$name]
  try { UiPress $node; $outcome = 'ok' } catch { $outcome = $_.Exception.Message }
  $result[$name] = [ordered]@{ outcome = $outcome; log = @($node.Log) }
}
$result | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.deepEqual(out.button, { outcome: 'ok', log: ['Invoke'] })
    assert.deepEqual(out.both, { outcome: 'ok', log: ['Invoke'] })
    assert.deepEqual(out.popupClosed, { outcome: 'ok', log: ['Expand'] })
    assert.deepEqual(out.popupOpen.log, [])
    assert.match(out.popupOpen.outcome, /^FAIL: .*Expanded, not collapsed.*: Settings$/)
    assert.deepEqual(out.neither.log, [])
    assert.match(out.neither.outcome, /^FAIL: .*neither Invoke nor ExpandCollapse: Settings$/)
  },
)

test(
  'an update through the app dismisses a start prompt, takes the update window the app opened itself or else asks through the menu, and closes a reopened tab that hides it (runs 46563961309, 47141940504)',
  needsPwsh,
  () => {
    const out = runPs(
      ['UiWaitFor', 'UiDismissStartPrompt', 'UiDialogAction', 'UiTriggerUpdate'],
      String.raw`
Microsoft.PowerShell.Utility\Add-Type -TypeDefinition @'
namespace System.Windows.Automation {
  public class ControlType {
    public static readonly ControlType Button = new ControlType(), Window = new ControlType(), MenuItem = new ControlType();
  }
}
'@
function Add-Type {}
function Start-Sleep {}
function UiSeen { @($script:shown) }
# A scripted app: what is on screen, and what each press brings up. A start
# prompt is modal, so nothing behind it can be read while it is up.
function UiControl($process, [string[]]$names, $type, $parent = $null, [switch]$Offscreen) {
  if ($names -contains 'Close tab') { $script:reads++ }
  foreach ($name in $names) {
    if ($script:shown -contains 'Skip' -and $name -ne 'Skip') { continue }
    if ($script:shown -contains $name) { return [pscustomobject]@{ Current = [pscustomobject]@{ Name = $name } } }
  }
}
# "<name>#<n>" says what the n-th press of a control brings up, when that differs
function UiPress($control) {
  $name = $control.Current.Name
  $script:pressed.Add($name)
  $key = "$name#$(@($script:pressed | Where-Object { $_ -eq $name }).Count)"
  if (-not $script:opens.ContainsKey($key)) { $key = $name }
  $script:shown = @($script:shown | Where-Object { $_ -ne $name }) + @($script:opens[$key])
}
$offer = @('Software Update', 'v0.13.1', 'Update Now')
$result = [ordered]@{}
$cases = [ordered]@{
  # the app's own check opened the window while the first-run guide was up
  appOffered = @{ shown = @('Skip', 'Menu'); opens = @{ Skip = $offer; 'Update Now' = @('Restart & Install') } }
  menu = @{ shown = @('Menu'); opens = @{ Menu = @('Check for Updates…'); 'Check for Updates…' = $offer; 'Update Now' = @('Restart & Install') } }
  # a reopened document's tab came in front of Home after the check and hid
  # its window (run 47141940504)
  reopenedTab = @{ shown = @('Menu'); opens = @{ Menu = @('Check for Updates…'); 'Check for Updates…#1' = @('Close tab'); 'Close tab' = @('Menu'); 'Check for Updates…#2' = $offer; 'Update Now' = @('Restart & Install') } }
  # the reopened tab is in front from the start, hiding the menu, and the
  # first press is lost while the document loads (run 47156524773)
  initialTab = @{ shown = @('Close tab'); opens = @{ 'Close tab#1' = @('Close tab'); 'Close tab#2' = @('Menu'); Menu = @('Check for Updates…'); 'Check for Updates…' = $offer; 'Update Now' = @('Restart & Install') } }
}
foreach ($name in $cases.Keys) {
  $script:shown = $cases[$name].shown
  $script:opens = $cases[$name].opens
  $script:pressed = [System.Collections.Generic.List[string]]::new()
  $script:reads = 0
  try { UiTriggerUpdate ([pscustomobject]@{ Id = 1; HasExited = $false }) '0.13.1'; $outcome = 'ok' } catch { $outcome = $_.Exception.Message }
  $result[$name] = [ordered]@{ outcome = $outcome; pressed = @($script:pressed); reads = $script:reads }
}
$result | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.deepEqual(out.appOffered, {
      outcome: 'ok',
      pressed: ['Skip', 'Update Now', 'Restart & Install'],
      reads: out.appOffered.reads,
    })
    assert.deepEqual(out.menu, {
      outcome: 'ok',
      pressed: ['Menu', 'Check for Updates…', 'Update Now', 'Restart & Install'],
      reads: out.menu.reads,
    })
    // closed, and the menu used only once the tab is gone; the lost press is
    // repeated after a wait (six reads), not on every read
    assert.equal(out.initialTab.outcome, 'ok')
    assert.deepEqual(out.initialTab.pressed, [
      'Close tab',
      'Close tab',
      'Menu',
      'Check for Updates…',
      'Update Now',
      'Restart & Install',
    ])
    assert.ok(out.initialTab.reads >= 7, `Close tab read ${out.initialTab.reads} times`)
    assert.deepEqual(out.reopenedTab, {
      outcome: 'ok',
      reads: out.reopenedTab.reads,
      pressed: [
        'Menu',
        'Check for Updates…',
        'Close tab',
        'Menu',
        'Check for Updates…',
        'Update Now',
        'Restart & Install',
      ],
    })
  },
)

test(
  "the app's own update ends the run on the installer's still-open box and leaves the run alone without one (run 46567035658)",
  needsPwsh,
  () => {
    const out = runPs(
      ['Assert-NoStillOpenBox'],
      String.raw`
Add-Type -TypeDefinition @'
public static class MigrationDialogs {
  public static int BoxPid;
  public static string[] Find(int pid, string mustContain) {
    return pid == BoxPid && mustContain == "is still open" ? new[] { "SeuOffice Setup: SeuOffice is still open." } : new string[0];
  }
}
'@
function Get-LineageSurvivors($lineage) { @{ Survivors = @([pscustomobject]@{ Id = 10 }, [pscustomobject]@{ Id = 20 }) } }
function Stop-InstallerLineageStatus($lineage) { $script:stopped++; 'installer processes killed: 20 (SeuOffice-Setup-0.13.1.exe)' }
$result = [ordered]@{}
foreach ($case in @(@{ name = 'none'; pid = 0 }, @{ name = 'box'; pid = 20 })) {
  [MigrationDialogs]::BoxPid = $case.pid
  $script:stopped = 0
  try { Assert-NoStillOpenBox @{}; $outcome = 'ok' } catch { $outcome = $_.Exception.Message }
  $result[$case.name] = [ordered]@{ outcome = $outcome; stopped = $script:stopped }
}
$result | ConvertTo-Json -Compress
`,
    )
    assert.deepEqual(out.none, { outcome: 'ok', stopped: 0 })
    assert.equal(out.box.stopped, 1)
    assert.match(
      out.box.outcome,
      /^FAIL: the installer of the app's own update asks to close the app: SeuOffice Setup: SeuOffice is still open\. \(installer processes killed: 20 /,
    )
  },
)

test(
  'AppProcesses reads each image path once and skips processes that exit while it looks',
  needsPwsh,
  () => {
    const out = runPs(
      ['AppProcesses', 'ProcessImagePath'],
      String.raw`
function InstallDir { 'C:\Users\runner\AppData\Local\Programs\SeuOffice' }
function Proc([int]$id, [scriptblock]$path) {
  $p = [pscustomobject]@{ Id = $id }
  $p | Add-Member ScriptProperty Path $path
  $p
}
$global:exitingReads = 0
function Get-Process {
  Proc 1 { 'C:\Users\runner\AppData\Local\Programs\SeuOffice\SeuOffice.exe' }
  # exits between the first and the second read of Path
  Proc 2 { $global:exitingReads++; if ($global:exitingReads -eq 1) { 'C:\Users\runner\AppData\Local\Programs\SeuOffice\SeuOffice.exe' } else { $null } }
  # already gone: reading its image fails
  Proc 3 { throw [System.InvalidOperationException]::new('No process is associated with this object.') }
  Proc 4 { $null }
  Proc 5 { 'C:\Windows\explorer.exe' }
  Proc 6 { 'c:\users\runner\appdata\local\programs\seuoffice\resources\helper.exe' }
  # beside the folder, with a name it begins with (G6 run 47138622386: a Tauri
  # install in %LOCALAPPDATA%\SeuOffice and its updater's installer)
  Proc 7 { 'C:\Users\runner\AppData\Local\Programs\seuoffice-updater\pending\SeuOffice-Setup-0.13.1.exe' }
  Proc 8 { 'C:\Users\runner\AppData\Local\Programs\SeuOffice.previous\SeuOffice.exe' }
}
@{ ids = @(AppProcesses | ForEach-Object { $_.Id }); exitingReads = $global:exitingReads } | ConvertTo-Json -Compress
`,
    )
    // a process seen running from the install folder still counts; one whose
    // image cannot be read is not the app's
    assert.deepEqual(out.ids, [1, 2, 6])
    assert.equal(out.exitingReads, 1)
  },
)

// G6 run 47124128247: the v0.13.0 (Tauri) origin installed in its own folder,
// and every Windows job failed at the first start of %LOCALAPPDATA%\Programs\SeuOffice\SeuOffice.exe
test(
  'InstallDir finds an Electron, a Tauri and no install, and OriginShell tells the two shells apart',
  needsPwsh,
  () => {
    const root = mkdtempSync(join(tmpdir(), 'g6-install-dir-'))
    try {
      const out = runPs(
        ['InstallDir', 'OriginShell'],
        String.raw`
$root = $env:G6_ROOT
$electronDir = Join-Path $root 'Programs/SeuOffice'
$tauriDir = Join-Path $root 'SeuOffice'
New-Item -ItemType Directory -Force -Path (Join-Path $electronDir 'resources'), $tauriDir | Out-Null
Set-Content -LiteralPath (Join-Path $electronDir 'resources/app.asar') -Value 'asar'
$env:LOCALAPPDATA = Join-Path $root 'local'
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
function Get-ChildItem { [CmdletBinding()] param($Path) if ($Path -eq $uninstall) { $script:entries } }
function Get-ItemProperty { [CmdletBinding()] param($Path) $script:props[$Path] }
$cases = [ordered]@{
  # electron-builder: the folder under HKCU\Software\<its key>
  electron = @{
    entries = @([pscustomobject]@{ PSChildName = 'a1b2'; PSPath = "$uninstall\a1b2" })
    props = @{
      "$uninstall\a1b2" = [pscustomobject]@{ DisplayName = 'SeuOffice 0.12.15' }
      'HKCU:\Software\a1b2' = [pscustomobject]@{ InstallLocation = $electronDir }
    }
  }
  # Tauri: its own Uninstall key, the folder quoted
  tauri = @{
    entries = @([pscustomobject]@{ PSChildName = 'SeuOffice'; PSPath = "$uninstall\SeuOffice" })
    props = @{ "$uninstall\SeuOffice" = [pscustomobject]@{ DisplayName = 'SeuOffice'; InstallLocation = ('"' + $tauriDir + '"') } }
  }
  none = @{ entries = @(); props = @{} }
}
$result = [ordered]@{}
foreach ($name in $cases.Keys) {
  $script:entries = $cases[$name].entries
  $script:props = $cases[$name].props
  $result[$name] = [ordered]@{ dir = (InstallDir); shell = (OriginShell) }
}
$result.electronDir = $electronDir
$result.tauriDir = $tauriDir
$result.defaultDir = Join-Path $env:LOCALAPPDATA 'Programs\SeuOffice'
$result | ConvertTo-Json -Compress
`,
        { G6_ROOT: root },
      )
      assert.deepEqual(out.electron, { dir: out.electronDir, shell: 'electron' })
      assert.deepEqual(out.tauri, { dir: out.tauriDir, shell: 'tauri' })
      assert.equal(out.none.dir, out.defaultDir)
    } finally {
      rmSync(root, { recursive: true, force: true })
    }
  },
)

test(
  'RecentHas reads the recent list by file name and an unreadable list as not having it',
  needsPwsh,
  () => {
    const ud = mkdtempSync(join(tmpdir(), 'g6-recent-'))
    try {
      const out = runPs(
        ['RecentHas'],
        String.raw`
$ud = $env:G6_UD
$recent = Join-Path $ud 'recent.json'
$result = [ordered]@{ absent = (RecentHas 'migration-test.docx') }
Set-Content -LiteralPath $recent -Value '["/runner/out/other.docx", 7, "/runner/out/MIGRATION-TEST.docx"]'
$result.listed = (RecentHas 'migration-test.docx')
$result.other = (RecentHas 'missing.docx')
Set-Content -LiteralPath $recent -Value '["/runner/out/migration-test.docx"'
$result.damaged = (RecentHas 'migration-test.docx')
$result | ConvertTo-Json -Compress
`,
        { G6_UD: ud },
      )
      assert.deepEqual(out, { absent: false, listed: true, other: false, damaged: false })
    } finally {
      rmSync(ud, { recursive: true, force: true })
    }
  },
)

test(
  'SessionDropsDoc counts the document dropped only by a session record that is there, readable and without it',
  needsPwsh,
  () => {
    const ud = mkdtempSync(join(tmpdir(), 'g6-session-'))
    try {
      const out = runPs(
        ['SessionDropsDoc'],
        String.raw`
$ud = $env:G6_UD
$here = $env:G6_HERE
$record = Join-Path $ud 'session-record.json'
# the shell writes the record for an empty session too: none says nothing
$result = [ordered]@{ absent = (SessionDropsDoc 'migration-test.docx') }
Set-Content -LiteralPath $record -Value '{"version":1,"cleanExit":false,"startedAt":1764800000000,"restoreRun":false,"tabs":[{"kind":"docs","title":"x","filePath":"C:\\out\\MIGRATION-TEST.docx"}]}'
$result.held = (SessionDropsDoc 'migration-test.docx')
Set-Content -LiteralPath $record -Value '{"version":1,"cleanExit":false,"startedAt":1764800000000,"restoreRun":false,"tabs":[{"kind":"docs","title":"migration-test.docx"}]}'
$result.closed = (SessionDropsDoc 'migration-test.docx')
Set-Content -LiteralPath $record -Value '{"version":1,"tabs":['
$result.damaged = (SessionDropsDoc 'migration-test.docx')
$result | ConvertTo-Json -Compress
`,
        { G6_UD: ud, G6_HERE: import.meta.dirname },
      )
      assert.deepEqual(out, { absent: false, held: false, closed: true, damaged: false })
    } finally {
      rmSync(ud, { recursive: true, force: true })
    }
  },
)

test(
  'UiCloseDocTabs presses Close tab until the tab is gone and the session record drops the document (run 47156524773)',
  needsPwsh,
  () => {
    const out = runPs(
      ['UiWaitFor', 'UiCloseDocTabs'],
      String.raw`
Microsoft.PowerShell.Utility\Add-Type -TypeDefinition @'
namespace System.Windows.Automation {
  public class ControlType { public static readonly ControlType Button = new ControlType(); }
}
'@
function Start-Sleep {}
function UiSeen { 'seen' }
function UiControl($process, [string[]]$names, $type) {
  if ($script:tabOpen -and $names -contains 'Close tab') { return [pscustomobject]@{ Current = [pscustomobject]@{ Name = 'Close tab' } } }
}
# the first press is lost, as on the runner; the record drops the tab a few polls after it closes
function UiPress($control) { $script:presses++; if ($script:presses -ge 2) { $script:tabOpen = $false } }
function SessionDropsDoc([string]$leaf) { if (-not $script:tabOpen) { $script:after++ }; $script:after -ge 3 }
$script:tabOpen = $true; $script:presses = 0; $script:after = 0
try { UiCloseDocTabs ([pscustomobject]@{ Id = 1 }) 'migration-test.docx'; $outcome = 'ok' } catch { $outcome = $_.Exception.Message }
[ordered]@{ outcome = $outcome; presses = $script:presses; tabOpen = $script:tabOpen } | ConvertTo-Json -Compress
`,
    )
    assert.deepEqual(out, { outcome: 'ok', presses: 2, tabOpen: false })
  },
)

test('a Tauri origin is seeded without CDP, releases its marker at the update start and is updated through its UI', () => {
  const start = winDesktop.indexOf("if ($originShell -eq 'tauri') {")
  const electron = winDesktop.indexOf('} else {', start)
  assert.ok(start > 0 && electron > start)
  const tauriSeed = winDesktop.slice(start, electron)
  assert.doesNotMatch(
    tauriSeed,
    /Probe |probe\.mjs'\) (seed|update)|seed-ls|--remote-debugging-port/,
  )
  // each step strictly after the one before it
  const inOrder = (text, steps) => {
    let at = 0
    for (const step of steps) {
      const next = text.indexOf(step, at)
      assert.notEqual(next, -1, `${step} after ${steps[steps.indexOf(step) - 1] ?? 'the start'}`)
      at = next + step.length
    }
  }
  inOrder(tauriSeed, [
    'StartApp @($doc) -NoCdp',
    'RecentHas $docLeaf',
    // the shell reopens its tabs: the update must start at Home
    'UiCloseDocTabs $originApp $docLeaf',
    'StopApp',
    'seed-native-ls',
    'EnsureDpapiKeyHex $ud',
    '--dpapi-key-stdin',
  ])
  inOrder(winDesktop.slice(electron), [
    "$originApp = if ($originShell -eq 'tauri') { StartApp @() -NoCdp",
    'release-native-ls --profile $ud --ls-file $g6LsFile',
    'UiTriggerUpdate $originApp $ToVersion',
  ])
})

// How the C runtime of a Windows program splits its command line
// (CommandLineToArgvW): what the app receives from StartApp.
function windowsSplit(line) {
  const out = []
  let i = 0
  while (i < line.length) {
    while (line[i] === ' ' || line[i] === '\t') i++
    if (i >= line.length) break
    let arg = ''
    let quoted = false
    while (i < line.length && (quoted || (line[i] !== ' ' && line[i] !== '\t'))) {
      let slashes = 0
      while (line[i] === '\\') {
        slashes++
        i++
      }
      if (line[i] === '"') {
        arg += '\\'.repeat(slashes >> 1)
        if (slashes % 2) arg += '"'
        else quoted = !quoted
        i++
      } else {
        arg += '\\'.repeat(slashes)
        if (i < line.length && (quoted || (line[i] !== ' ' && line[i] !== '\t'))) arg += line[i++]
      }
    }
    out.push(arg)
  }
  return out
}

test('StartApp hands the app each argument whole, a path with spaces included', needsPwsh, () => {
  const cases = [
    ['C:\\Users\\runner admin\\out\\migration test.docx'],
    ['--remote-debugging-port=9229', 'C:\\out\\plain.docx'],
    ['a "quoted" word', 'trailing slash\\', 'C:\\dir with space\\', ''],
    ['back\\\\"slashes', '\\\\server\\share\\x y.docx'],
  ]
  const out = runPs(
    ['WindowsArgv'],
    String.raw`
$cases = $env:G6_CASES | ConvertFrom-Json
@($cases | ForEach-Object { WindowsArgv ([string[]]$_) }) | ConvertTo-Json -Compress -AsArray
`,
    { G6_CASES: JSON.stringify(cases) },
  )
  assert.equal(out.length, cases.length)
  out.forEach((line, i) => assert.deepEqual(windowsSplit(line), cases[i], line))
})

test(
  'EnsureDpapiKeyHex sets the key inside os_crypt and keeps what else Local State holds there',
  needsPwsh,
  () => {
    const out = runPs(
      ['LocalStateWithKey'],
      String.raw`
$result = [ordered]@{}
$state = '{"browser":{"enabled_labs_experiments":[]},"os_crypt":{"audit_enabled":true,"app_bound_encrypted_key":"QVBQQg=="}}' | ConvertFrom-Json
$result.kept = LocalStateWithKey $state 'RFBBUEk='
$result.none = LocalStateWithKey ('{"browser":{}}' | ConvertFrom-Json) 'RFBBUEk='
try { $null = LocalStateWithKey ('{"os_crypt":"x"}' | ConvertFrom-Json) 'RFBBUEk='; $result.notObject = 'ok' } catch { $result.notObject = $_.Exception.Message }
$result | ConvertTo-Json -Compress -Depth 6
`,
    )
    assert.deepEqual(out.kept, {
      browser: { enabled_labs_experiments: [] },
      os_crypt: {
        audit_enabled: true,
        app_bound_encrypted_key: 'QVBQQg==',
        encrypted_key: 'RFBBUEk=',
      },
    })
    assert.deepEqual(out.none, { browser: {}, os_crypt: { encrypted_key: 'RFBBUEk=' } })
    assert.match(out.notObject, /^FAIL: .*os_crypt/)
  },
)

test(
  'the Tauri store is read where the shell keeps it, with and without a scratch userData folder',
  needsPwsh,
  () => {
    const ud = 'C:\\Users\\runner\\AppData\\Roaming\\seuoffice'
    const out = runPs(
      ['TauriStoreArgs'],
      String.raw`
$result = [ordered]@{}
$env:SEUOFFICE_USER_DATA = $null
$result.default = @(TauriStoreArgs)
$env:SEUOFFICE_USER_DATA = $env:G6_UD
$result.scratch = @(TauriStoreArgs)
$result | ConvertTo-Json -Compress
`,
      { G6_UD: ud },
    )
    assert.deepEqual(out.default, [])
    // store_for in crates/shell/src/native/policy.rs: Storage::Default under a scratch root
    const id = createHash('sha256').update(ud, 'utf8').digest().subarray(0, 16).toString('hex')
    assert.equal(out.scratch[0], '--tauri-storage-dir')
    assert.equal(out.scratch[1].replaceAll('/', '\\'), `${ud}\\webview2\\${id}`)
  },
)

test(
  'an installed Tauri build is checked through its UI and never through CDP, whatever the feed',
  needsPwsh,
  () => {
    const out = runPs(
      ['InstalledThroughUi', 'CheckInstalled'],
      String.raw`
$docLeaf = 'migration-test.docx'; $g6Fixture = 'fixture.json'; $Out = 'out'
function Start-Sleep {}
function StartApp([string[]]$extra, [switch]$NoCdp) { $script:calls.Add("start nocdp=$NoCdp"); [pscustomobject]@{ Id = 1 } }
function UiCheckCandidate($process, $leaf, $version, $fixture) { $script:calls.Add("ui $version") }
function Probe([string[]]$arguments) { $script:calls.Add("cdp $($arguments[0]) $($arguments[-1])") }
$result = [ordered]@{}
foreach ($case in @(
    @{ name = 'tauriModified'; shell = 'tauri'; feed = $false; candidate = $true },
    @{ name = 'tauriKept'; shell = 'tauri'; feed = $false; candidate = $false },
    @{ name = 'electronModified'; shell = 'electron'; feed = $false; candidate = $true },
    @{ name = 'electronOriginalFeed'; shell = 'electron'; feed = $true; candidate = $true },
    @{ name = 'electronKeptOriginalFeed'; shell = 'electron'; feed = $true; candidate = $false })) {
  $script:installed = $case.shell
  function OriginShell { $script:installed }
  $NoFeedRewrite = [switch]$case.feed
  $script:calls = [System.Collections.Generic.List[string]]::new()
  CheckInstalled '0.13.1' -Candidate:$case.candidate
  $result[$case.name] = @($script:calls)
}
$result | ConvertTo-Json -Compress
`,
    )
    assert.deepEqual(out.tauriModified, ['start nocdp=True', 'ui 0.13.1'])
    assert.deepEqual(out.tauriKept, ['start nocdp=True', 'ui 0.13.1'])
    assert.deepEqual(out.electronModified, ['start nocdp=False', 'cdp check 0.13.1'])
    assert.deepEqual(out.electronOriginalFeed, ['start nocdp=True', 'ui 0.13.1'])
    assert.deepEqual(out.electronKeptOriginalFeed, ['start nocdp=False', 'cdp check 0.13.1'])
  },
)

// Codex review of PR #2: with the feed rewritten, an Electron origin wrote no
// g6-fixture.json, and the Tauri candidate's UI check then verified against
// a file that was not there.
test(
  'an Electron origin is seeded with the marker and the G6 fixture in both feed modes, so a Tauri candidate can be verified',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-electron-seed-'))
    try {
      const out = runPs(
        ['SeedElectronOrigin', 'InstalledThroughUi', 'CheckInstalled'],
        String.raw`
$Out = $env:G6_DIR; $ud = $env:G6_DIR; $here = $env:G6_DIR; $Port = 9229
$doc = Join-Path $Out 'migration-test.docx'; $docLeaf = 'migration-test.docx'
$seedPath = Join-Path $Out 'seed.json'
$g6LsFile = Join-Path $Out 'g6-localstorage.json'
$g6Fixture = Join-Path $Out 'g6-fixture.json'
function Start-Sleep {}
function StopApp {}
function StartApp([string[]]$extra, [switch]$NoCdp) { [pscustomobject]@{ Id = 1 } }
function ReadDpapiKeyHex([string]$profilePath) { 'aa' * 32 }
function OriginShell { 'tauri' }
function Probe([string[]]$arguments) {
  if ($arguments[0] -eq 'seed') { '{"aiKey":"sk-cdp"}' | Set-Content -LiteralPath $arguments[2] }
  else { $script:calls.Add("cdp $($arguments[0])") }
}
# g6-profile.mjs, as far as the seeding goes: it writes what it is asked to
function node {
  $script:calls.Add("node $($args[1])")
  $outAt = [array]::IndexOf($args, '--out')
  if ($args[1] -eq 'seed-ls') { '{"key":"g6.migration.marker"}' | Set-Content -LiteralPath $args[$outAt + 1] }
  if ($args[1] -eq 'seed') { '{"aiKey":{"plain":"sk-sealed"}}' | Set-Content -LiteralPath $args[$outAt + 1] }
  $global:LASTEXITCODE = 0
}
function UiCheckCandidate($process, $leaf, $version, $fixture) {
  $script:calls.Add("ui $version fixture=$(Test-Path -LiteralPath $fixture)")
}
$result = [ordered]@{}
foreach ($mode in @('modified', 'original')) {
  Remove-Item -Force -ErrorAction SilentlyContinue $g6Fixture, $g6LsFile, $seedPath
  $NoFeedRewrite = [switch]($mode -eq 'original')
  $script:calls = [System.Collections.Generic.List[string]]::new()
  SeedElectronOrigin
  # the update to a Tauri candidate, then its check
  CheckInstalled '0.13.1' -Candidate
  $result[$mode] = [ordered]@{
    calls = @($script:calls)
    seedKey = (Get-Content -Raw -LiteralPath $seedPath | ConvertFrom-Json).aiKey
  }
}
$result | ConvertTo-Json -Compress -Depth 4
`,
        { G6_DIR: dir },
      )
      for (const mode of ['modified', 'original']) {
        assert.deepEqual(
          out[mode].calls,
          ['node seed-ls', 'node seed', 'ui 0.13.1 fixture=True'],
          mode,
        )
        // the CDP check of a rollback compares against the key g6-profile.mjs sealed
        assert.equal(out[mode].seedKey, 'sk-sealed', mode)
      }
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },
)
