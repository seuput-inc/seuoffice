import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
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
  assert.match(killBody, /Stop-InstallerLineage\s+\$installerLineage\s+30000/)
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
  const waitExitIdx = killBody.indexOf('Stop-InstallerLineage $installerLineage 30000')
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
    /RestoreIfeo/,
    /\$held\.Dispose\(\)/,
    /Close-ProcessStartRecorder/,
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

test(
  'Wait-ProcessExitBounded kills the whole process tree on timeout and fails; no unbounded process waits remain (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-tree-'))
    try {
      const out = runPs(
        [...treeFns, 'Wait-ProcessExitBounded'],
        String.raw`
$pidFile = Join-Path $env:TREE_DIR 'child.pid'
$parentJs = Join-Path $env:TREE_DIR 'parent.cjs'
Set-Content -LiteralPath $parentJs -Value "const c=require('child_process').spawn(process.execPath,['-e','setTimeout(()=>{},60000)'],{stdio:'ignore'});require('fs').writeFileSync(process.argv[2],String(c.pid));setTimeout(()=>{},60000)"
$parent = Start-Process -FilePath $env:NODE_EXE -ArgumentList @($parentJs, $pidFile) -PassThru -NoNewWindow
$null = $parent.Handle
for ($i = 0; $i -lt 100 -and -not (Test-Path -LiteralPath $pidFile); $i++) { Start-Sleep -Milliseconds 100 }
$childPid = [int](Get-Content -Raw -LiteralPath $pidFile)
$failure = $null
try { Wait-ProcessExitBounded $parent 500 'stuck recovery command' } catch { $failure = $_.Exception.Message }
$childAlive = $true
for ($i = 0; $i -lt 50; $i++) {
  if (-not (Get-Process -Id $childPid -ErrorAction SilentlyContinue)) { $childAlive = $false; break }
  Start-Sleep -Milliseconds 100
}
if ($childAlive) { Stop-Process -Id $childPid -Force -ErrorAction SilentlyContinue }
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
function RestoreIfeo { }
function StopApp { }
function CleanupProxyTls { }
function Close-ProcessStartRecorder($recorder) { }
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

test(
  'Invoke-BoundedProcess keeps its deadline when a child holds the output pipes, kills that child, and fails (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-pipe-'))
    try {
      const out = runPs(
        [...treeFns, 'Invoke-BoundedProcess'],
        String.raw`
$pidFile = Join-Path $env:PIPE_DIR 'child.pid'
$parentJs = Join-Path $env:PIPE_DIR 'parent.cjs'
# The child inherits stdout and stderr and outlives its parent by far.
Set-Content -LiteralPath $parentJs -Value "const c=require('child_process').spawn(process.execPath,['-e','setTimeout(()=>{},20000)'],{stdio:['ignore','inherit','inherit']});require('fs').writeFileSync(process.argv[2],String(c.pid));setTimeout(()=>process.exit(0),300)"
$clock = [Diagnostics.Stopwatch]::StartNew()
$failure = $null
try { Invoke-BoundedProcess $env:NODE_EXE @($parentJs, $pidFile) 1500 'run a child that keeps the pipes' } catch { $failure = $_.Exception.Message }
$elapsedMs = $clock.ElapsedMilliseconds
$childPid = [int](Get-Content -Raw -LiteralPath $pidFile)
$childAlive = [bool](Get-Process -Id $childPid -ErrorAction SilentlyContinue)
if ($childAlive) { Stop-Process -Id $childPid -Force -ErrorAction SilentlyContinue }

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

// Functions that record process starts and rebuild a lineage from them.
const lineageFns = [
  'Get-ProcessParentMap',
  'New-ProcessStartRecorder',
  'Start-ProcessStartRecorder',
  'Close-ProcessStartRecorder',
  'Read-ProcessStarts',
  'Find-ProcessStart',
  'Sync-ProcessStartRecorder',
  'Get-ProcessLineage',
  'Open-ListedProcess',
  'Test-ProcessPathAllowed',
  'New-ProcessLineage',
  'Get-LineageSurvivors',
  'Format-LineageProcesses',
  'Stop-InstallerLineage',
  'Stop-InstallerLineageStatus',
  'Wait-LineageEnded',
  'Wait-InstallerExit',
  'Wait-InstallerState',
]

// Node scripts standing in for an installer and what it starts. Each writes a
// marker named after its PID and, unless G6_LOSE names its role, a start
// record: the injected stand-in for Win32_ProcessStartTrace, which macOS and
// Linux do not have. The parent is the process that started it (G6_PARENT),
// as Windows reports it, even when that parent has already exited.
function writeLineageScripts(dir) {
  const lib = `const fs=require('fs'),path=require('path'),cp=require('child_process');
function recFor(id,parent,role){fs.writeFileSync(path.join(process.env.G6_DIR,id+'.proc'),'');
if(process.env.G6_LOSE!==role)fs.appendFileSync(process.env.G6_START_LOG,JSON.stringify({Id:id,ParentId:parent,Name:role,Created:Date.now()})+'\\n')}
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

// The machine, as far as the start records and the process listing go, is
// this shell and the processes the test starts.
const testRecorder = String.raw`
$env:G6_DIR = $env:LINEAGE_DIR
$env:G6_START_LOG = Join-Path $env:LINEAGE_DIR 'starts.jsonl'
$null = New-Item -ItemType File -Force -Path $env:G6_START_LOG
$testStarted = [datetime]::Now.AddSeconds(-1)
$realParentMap = (Get-Item Function:\Get-ProcessParentMap).ScriptBlock
function Get-ProcessParentMap {
  $known = [System.Collections.Generic.HashSet[int]]::new()
  $null = $known.Add($PID)
  foreach ($marker in Get-ChildItem -LiteralPath $env:G6_DIR -Filter '*.proc') { $null = $known.Add([int]$marker.BaseName) }
  & $realParentMap | Where-Object { $known.Contains($_.Id) }
}
$readState = @{ Lines = 0 }
function New-TestRecorder {
  New-ProcessStartRecorder -Read {
    $lines = [IO.File]::ReadAllText($env:G6_START_LOG).Split([char]10)
    for ($i = $readState.Lines; $i -lt $lines.Count - 1; $i++) {
      $start = $lines[$i] | ConvertFrom-Json
      [pscustomobject]@{ Id = $start.Id; ParentId = $start.ParentId; Name = $start.Name; Created = [datetime]::UnixEpoch.AddMilliseconds($start.Created) }
    }
    $readState.Lines = [Math]::Max($readState.Lines, $lines.Count - 1)
  } -StartCanary { [System.Diagnostics.Process]::Start($env:NODE_EXE, (Join-Path $env:G6_DIR 'canary.cjs')) } -Close { }
}
function Test-Alive([int]$id) { [bool](Get-Process -Id $id -ErrorAction SilentlyContinue) }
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
# Kills what the test started and still runs, never a recycled PID.
function Remove-TestProcesses {
  foreach ($marker in Get-ChildItem -LiteralPath $env:G6_DIR -Filter '*.proc') {
    $p = Get-Process -Id ([int]$marker.BaseName) -ErrorAction SilentlyContinue
    if ($p -and $p.StartTime -ge $testStarted -and @($env:NODE_EXE, $env:G6_APP_EXE) -contains $p.Path) { $p.Kill($true) }
  }
}
`

test(
  'start records rebuild a lineage: exited parents still link children, recycled PIDs do not, and lost or malformed records and a silent trace fail closed (P1)',
  needsPwsh,
  () => {
    const out = runPs(
      lineageFns,
      String.raw`
function Get-ProcessParentMap { [pscustomobject]@{ Id = 50; ParentId = 1; Started = [datetime]::UtcNow.AddHours(-1) } }
$queue = [System.Collections.Generic.List[object]]::new()
$recorder = New-ProcessStartRecorder -Read { $queue.ToArray(); $queue.Clear() } -StartCanary { } -Close { }
$t0 = $recorder.Opened.AddSeconds(1)
function Add-Start($id, $parent, $name, $seconds) {
  $queue.Add([pscustomobject]@{ Id = $id; ParentId = $parent; Name = $name; Created = $t0.AddSeconds($seconds) })
}
Add-Start 100 50 'installer' 0
Add-Start 200 100 'mid' 1
Add-Start 400 200 'gc' 2
# PID 200 is recycled by an unrelated process once the middle child exited.
Add-Start 200 50 'unrelated' 10
Add-Start 300 200 'unrelated-child' 11
Add-Start 500 400 'great-grandchild' 12
Read-ProcessStarts $recorder
$cases = [ordered]@{}
$root = Find-ProcessStart $recorder 100 $t0.AddMilliseconds(40)
$cases.members = @(Get-ProcessLineage $recorder $root | ForEach-Object { "$($_.Id):$($_.Name)" })
$cases.recycled = (Find-ProcessStart $recorder 200 $t0.AddSeconds(10.4)).Name
$cases.original = (Find-ProcessStart $recorder 200 $t0.AddSeconds(1.2)).Name
$cases.between = $null -eq (Find-ProcessStart $recorder 200 $t0.AddSeconds(6))
# A process started after the root under a parent nobody recorded.
Add-Start 600 999 'orphan' 13
Read-ProcessStarts $recorder
$cases.lost = $null
try { $null = Get-ProcessLineage $recorder $root } catch { $cases.lost = $_.Exception.Message }
$queue.Add([pscustomobject]@{ Id = 0; ParentId = 1; Name = 'bad'; Created = $t0 })
$cases.malformed = $null
try { Read-ProcessStarts $recorder } catch { $cases.malformed = $_.Exception.Message }
$queue.Clear()
$queue.Add([pscustomobject]@{ Id = 700; ParentId = 1; Name = 'no-time'; Created = $null })
$cases.noTime = $null
try { Read-ProcessStarts $recorder } catch { $cases.noTime = $_.Exception.Message }
$queue.Clear()
# A trace that never reports the canary cannot prove anything.
$silent = New-ProcessStartRecorder -Read { } -StartCanary { [System.Diagnostics.Process]::Start($env:NODE_EXE, '-e 0') } -Close { }
$cases.silent = $null
try { Sync-ProcessStartRecorder $silent 500 } catch { $cases.silent = $_.Exception.Message }
# Where Win32_ProcessStartTrace does not exist, the recorder refuses to start.
$cases.noTrace = $null
if (-not $IsWindows) { try { $null = Start-ProcessStartRecorder } catch { $cases.noTrace = $_.Exception.Message } }
$cases | ConvertTo-Json -Compress -Depth 4
`,
    )
    assert.deepEqual(out.members, ['100:installer', '200:mid', '400:gc', '500:great-grandchild'])
    assert.equal(out.recycled, 'unrelated')
    assert.equal(out.original, 'mid')
    assert.equal(out.between, true)
    assert.match(out.lost ?? '', /600 \(orphan\).*999.*start record was lost/)
    assert.match(out.malformed ?? '', /malformed process start record/)
    assert.match(out.noTime ?? '', /malformed process start record/)
    assert.match(out.silent ?? '', /canary process \d+ within 500ms/)
    if (process.platform !== 'win32') assert.match(out.noTrace ?? '', /needs Windows/)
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
        testRecorder +
          String.raw`
$cases = [ordered]@{}
try {
  $recorder = New-TestRecorder
  $installerJs = Join-Path $env:G6_DIR 'installer.cjs'

  # Before the first look: nothing looks at the installer until the middle
  # child has started the grandchild and exited.
  $installer = Start-Node @($installerJs, 'first', 'exit')
  $gc = Read-Pid 'first.gc.pid'
  $mid = Read-Pid 'first.mid.pid'
  Wait-Gone $mid
  $midGoneFirst = -not (Test-Alive $mid)
  $lineage = New-ProcessLineage $recorder $installer
  $failure = $null
  $tracked = @()
  try { $tracked = @(Stop-InstallerLineage $lineage 10000) } catch { $failure = $_.Exception.Message }
  $cases.first = @{
    midGoneFirst = $midGoneFirst; failure = $failure; trackedGc = $tracked -contains $gc
    trackedMid = $tracked -contains $mid; gcAlive = (Test-Alive $gc); installerExited = $installer.HasExited
  }

  # Between two looks 2 s apart: the middle child starts after 700 ms and
  # exits at once. Every look reads the records first, the successful one too.
  $installer = Start-Node @($installerJs, 'between', 'exit', '700')
  $lineage = New-ProcessLineage $recorder $installer
  $sequence = [System.Collections.Generic.List[string]]::new()
  $innerRead = $recorder.Read
  $recorder.Read = { $sequence.Add('read'); & $innerRead }.GetNewClosure()
  $gcFile = Join-Path $env:G6_DIR 'between.gc.pid'
  $midFile = Join-Path $env:G6_DIR 'between.mid.pid'
  $ready = Wait-InstallerState $lineage 15000 2000 {
    $sequence.Add('look')
    if ((Test-Path -LiteralPath $gcFile) -and (Test-Path -LiteralPath $midFile) -and
        -not (Test-Alive ([int](Get-Content -Raw -LiteralPath $midFile)))) {
      [int](Get-Content -Raw -LiteralPath $gcFile)
    }
  }
  $recorder.Read = $innerRead
  $failure = $null
  $tracked = @()
  try { $tracked = @(Stop-InstallerLineage $lineage 10000) } catch { $failure = $_.Exception.Message }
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
  try { $null = Stop-InstallerLineage (New-ProcessLineage $recorder $installer) 5000 } catch { $failure = $_.Exception.Message }
  $cases.lostMid = @{ failure = $failure }
  Remove-TestProcesses

  # The grandchild's record is lost while it runs under a live member, and it
  # started well before the barrier.
  $env:G6_LOSE = 'gc'
  $installer = Start-Node @($installerJs, 'lostgc', 'stay')
  $env:G6_LOSE = $null
  $gc = Read-Pid 'lostgc.gc.pid'
  Start-Sleep -Milliseconds 4500
  $failure = $null
  try { $null = Stop-InstallerLineage (New-ProcessLineage $recorder $installer) 5000 } catch { $failure = $_.Exception.Message }
  $cases.lostGc = @{ failure = $failure; gc = $gc }
  Remove-TestProcesses

  # A root without its own record cannot be tracked.
  $bare = Start-Node @('-e', 'setTimeout(()=>{},60000)')
  $failure = $null
  try { $null = Stop-InstallerLineage (New-ProcessLineage $recorder $bare) 3000 } catch { $failure = $_.Exception.Message }
  $cases.bareRoot = $failure
  $bare.Kill($true)

  # The wait ends with $null when the installer exits first or the deadline passes.
  $quick = Start-Node @('-e', 'process.exit(0)')
  $cases.exited = Wait-InstallerState (New-ProcessLineage $recorder $quick) 15000 100 { $null }
  $slow = Start-Node @('-e', 'setTimeout(()=>{},60000)')
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $cases.timedOut = Wait-InstallerState (New-ProcessLineage $recorder $slow) 600 100 { $null }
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

      assert.match(out.lostMid.failure ?? '', /no start record.*start record was lost/)
      assert.match(
        out.lostGc.failure ?? '',
        new RegExp(`process ${out.lostGc.gc},.*no start record`),
      )
      assert.match(out.bareRoot ?? '', /has no start record/)
      assert.equal(out.exited, null)
      assert.equal(out.timedOut, null)
      assert.ok(out.timeoutMs < 600 + 5000, `deadline overrun: ${out.timeoutMs}ms`)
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
        testRecorder +
          String.raw`
$cases = [ordered]@{}
try {
  $recorder = New-TestRecorder
  $installer = Start-Node @((Join-Path $env:G6_DIR 'installer-app.cjs'))
  $app = Read-Pid 'app.pid'
  $webview = Read-Pid 'webview.gc.pid'
  $stray = Read-Pid 'stray.gc.pid'
  $lineage = New-ProcessLineage $recorder $installer
  # The installer itself ends; what it started runs on.
  $installer.Kill()
  $null = $installer.WaitForExit(5000)
  $cases.stray = $null
  try { Wait-LineageEnded $lineage 1000 @($env:G6_APP_EXE) } catch { $cases.stray = $_.Exception.Message }
  Stop-Process -Id $stray -Force
  Wait-Gone $stray
  $cases.allowed = $null
  try { Wait-LineageEnded $lineage 1000 @($env:G6_APP_EXE) } catch { $cases.allowed = $_.Exception.Message }
  $cases.strict = $null
  try { Wait-LineageEnded $lineage 1000 } catch { $cases.strict = $_.Exception.Message }
  $cases.tracked = @(Stop-InstallerLineage $lineage 10000)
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
        testRecorder +
          String.raw`
$cases = [ordered]@{}
try {
  $recorder = New-TestRecorder
  $installer = Start-Node @((Join-Path $env:G6_DIR 'installer.cjs'), 'slow', 'stay')
  $gc = Read-Pid 'slow.gc.pid'
  $mid = Read-Pid 'slow.mid.pid'
  $ticks = [System.Collections.Generic.List[int]]::new()
  $cases.failure = $null
  try { Wait-InstallerExit (New-ProcessLineage $recorder $installer) 1500 'the installer' { $ticks.Add(1) } } catch { $cases.failure = $_.Exception.Message }
  $cases.installerExited = $installer.HasExited
  $cases.midAlive = Test-Alive $mid
  $cases.gcAlive = Test-Alive $gc
  $cases.ticks = $ticks.Count

  $quick = Start-Node @((Join-Path $env:G6_DIR 'quick.cjs'))
  Wait-InstallerExit (New-ProcessLineage $recorder $quick) 30000 'the quick installer' $null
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
      assert.match(out.failure, /installer processes killed/)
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

test('the run records process starts before the installer can start and passes only after every installer lineage ended (P1)', () => {
  const recorderStarted = winDesktop.indexOf('$processStarts = Start-ProcessStartRecorder')
  const updateTriggered = winDesktop.indexOf(
    "& node (Join-Path $here 'probe.mjs') update --port $Port --version $ToVersion",
  )
  assert.ok(recorderStarted > 0 && recorderStarted < winDesktop.indexOf('$installersBefore = '))
  assert.ok(recorderStarted < updateTriggered)
  const start = winDesktop.slice(
    winDesktop.indexOf('function Start-ProcessStartRecorder'),
    winDesktop.indexOf('function Close-ProcessStartRecorder'),
  )
  assert.match(start, /IsAdmin/)
  assert.match(start, /Register-CimIndicationEvent\s+-ClassName\s+Win32_ProcessStartTrace\b/)

  const killStart = winDesktop.indexOf("if ($Fault -eq 'kill-installer' -and $installer)")
  const killBody = winDesktop.slice(
    killStart,
    winDesktop.indexOf("} elseif ($Fault -eq 'block-start'", killStart),
  )
  const kill = killBody.indexOf('Stop-InstallerLineage $installerLineage')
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
