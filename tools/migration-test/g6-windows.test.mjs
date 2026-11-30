import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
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
  assert.match(killBody, /Stop-ProcessTree\s+\$installerTree\s+30000/)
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
  const waitExitIdx = killBody.indexOf('Stop-ProcessTree $installerTree 30000')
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
function Close-ProcessTree($tree) { }
$held = $null
$installerTree = $null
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

test(
  'Wait-InstallerExit kills the whole installer tree on timeout, verifies nothing survived, and fails (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-inst-'))
    try {
      const out = runPs(
        [...treeFns, 'Wait-InstallerExit'],
        String.raw`
$pidFile = Join-Path $env:INST_DIR 'child.pid'
$parentJs = Join-Path $env:INST_DIR 'installer.cjs'
Set-Content -LiteralPath $parentJs -Value "const c=require('child_process').spawn(process.execPath,['-e','setTimeout(()=>{},60000)'],{stdio:'ignore'});require('fs').writeFileSync(process.argv[2],String(c.pid));setTimeout(()=>{},60000)"
$installer = Start-Process -FilePath $env:NODE_EXE -ArgumentList @($parentJs, $pidFile) -PassThru -NoNewWindow
$null = $installer.Handle
for ($i = 0; $i -lt 100 -and -not (Test-Path -LiteralPath $pidFile); $i++) { Start-Sleep -Milliseconds 100 }
$childPid = [int](Get-Content -Raw -LiteralPath $pidFile)
$ticks = [System.Collections.Generic.List[int]]::new()
$failure = $null
$tree = New-ProcessTree $installer
try { Wait-InstallerExit $tree 1500 'the installer' { $ticks.Add(1) } } catch { $failure = $_.Exception.Message }
Close-ProcessTree $tree
# Stop-ProcessTree verified the tree, so the child must already be gone.
$childAlive = [bool](Get-Process -Id $childPid -ErrorAction SilentlyContinue)
if ($childAlive) { Stop-Process -Id $childPid -Force -ErrorAction SilentlyContinue }

$quickJs = Join-Path $env:INST_DIR 'quick.cjs'
Set-Content -LiteralPath $quickJs -Value 'setTimeout(()=>process.exit(4),200)'
$quick = Start-Process -FilePath $env:NODE_EXE -ArgumentList @($quickJs) -PassThru -NoNewWindow
$null = $quick.Handle
$quickTree = New-ProcessTree $quick
Wait-InstallerExit $quickTree 30000 'the quick installer' $null
Close-ProcessTree $quickTree

# A member that does not die is reported by PID instead of counted as stopped.
function Update-ProcessTree($tree) { }
$stubborn = [pscustomobject]@{ Id = 4242; HasExited = $false }
$stubborn | Add-Member ScriptMethod Kill { param($all) }
$stubborn | Add-Member ScriptMethod WaitForExit { param($ms) $false }
$stubborn | Add-Member ScriptMethod Dispose { }
$fakeTree = @{ Root = $stubborn; Members = @{ 4242 = @{ Process = $stubborn; Started = [datetime]::Now } } }
$survivor = $null
try { Stop-ProcessTree $fakeTree 300 } catch { $survivor = $_.Exception.Message }
@{
  failure = $failure; installerExited = $installer.HasExited; childAlive = $childAlive
  ticks = $ticks.Count; quickExit = $quick.ExitCode; survivor = $survivor
} | ConvertTo-Json -Compress
`,
        { INST_DIR: dir },
      )
      assert.match(out.failure ?? '', /the installer/)
      assert.match(out.failure, /1500ms/)
      assert.match(out.failure, /process tree killed/)
      assert.equal(out.installerExited, true)
      assert.equal(out.childAlive, false, 'the installer child must be killed with the tree')
      assert.ok(out.ticks > 0, 'the caller must get a tick to answer dialogs')
      assert.equal(out.quickExit, 4)
      assert.match(out.survivor ?? '', /4242/)
      assert.match(out.survivor, /still running/)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }

    // No installer timeout or failure path may stop only the parent process.
    assert.doesNotMatch(winDesktop, /Stop-Process\s+-Id\s+\$installer\.Id/)
    assert.equal(winDesktop.match(/Wait-InstallerExit\s+\$installerTree\s+600000/g)?.length, 2)
  },
)

test(
  'the installer tree is tracked from discovery: a grandchild orphaned by an exited child is killed and verified before installer-killed (P1)',
  needsPwsh,
  () => {
    const dir = mkdtempSync(join(tmpdir(), 'g6-win-orphan-'))
    try {
      const out = runPs(
        [...treeFns, 'Wait-InstallerState'],
        String.raw`
$midJs = Join-Path $env:ORPHAN_DIR 'mid.cjs'
$installerJs = Join-Path $env:ORPHAN_DIR 'installer.cjs'
# The middle child starts a detached grandchild and exits, so the grandchild
# outlives its parent while the installer itself keeps running.
Set-Content -LiteralPath $midJs -Value "const fs=require('fs');const g=require('child_process').spawn(process.execPath,['-e','setTimeout(()=>{},60000)'],{stdio:'ignore',detached:true});g.unref();fs.writeFileSync(process.argv[3],String(process.pid));fs.writeFileSync(process.argv[2],String(g.pid));setTimeout(()=>process.exit(0),1500)"
Set-Content -LiteralPath $installerJs -Value "require('child_process').spawn(process.execPath,process.argv.slice(2),{stdio:'ignore'});setTimeout(()=>{},60000)"
function Start-Installer([string]$tag) {
  $gc = Join-Path $env:ORPHAN_DIR "$tag.gc.pid"
  $mid = Join-Path $env:ORPHAN_DIR "$tag.mid.pid"
  $p = Start-Process -FilePath $env:NODE_EXE -ArgumentList @($installerJs, $midJs, $gc, $mid) -PassThru -NoNewWindow
  $null = $p.Handle
  return @{ Process = $p; Gc = $gc; Mid = $mid }
}
function Test-Alive([int]$id) { [bool](Get-Process -Id $id -ErrorAction SilentlyContinue) }
# Ready once the grandchild is running and its parent has exited.
function Orphaned($run) {
  if (-not ((Test-Path -LiteralPath $run.Gc) -and (Test-Path -LiteralPath $run.Mid))) { return $null }
  if (Test-Alive ([int](Get-Content -Raw -LiteralPath $run.Mid))) { return $null }
  return [int](Get-Content -Raw -LiteralPath $run.Gc)
}
$cases = [ordered]@{}

# Tracked from discovery, as the kill-installer fault does.
$run = Start-Installer 'tracked'
$tree = New-ProcessTree $run.Process
$gcPid = Wait-InstallerState $tree 15000 100 { Orphaned $run }
$killFailure = $null
try { Stop-ProcessTree $tree 10000 } catch { $killFailure = $_.Exception.Message }
$cases.tracked = @{
  ready = [bool]$gcPid; tracked = $tree.Members.ContainsKey([int]$gcPid)
  killFailure = $killFailure; gcAlive = (Test-Alive $gcPid); installerExited = $run.Process.HasExited
}
Close-ProcessTree $tree
if ($gcPid -and (Test-Alive $gcPid)) { Stop-Process -Id $gcPid -Force -ErrorAction SilentlyContinue }

# A tree first built at kill time cannot see the orphan: the scenario is real.
$run = Start-Installer 'late'
for ($i = 0; $i -lt 150 -and -not ($late = Orphaned $run); $i++) { Start-Sleep -Milliseconds 100 }
$lateTree = New-ProcessTree $run.Process
$cases.lateTracked = $lateTree.Members.ContainsKey([int]$late)
try { Stop-ProcessTree $lateTree 10000 } catch { }
Close-ProcessTree $lateTree
$cases.lateGcAlive = Test-Alive $late
if ($late -and (Test-Alive $late)) { Stop-Process -Id $late -Force -ErrorAction SilentlyContinue }

# A bare process is refused: the tree must come from the caller's tracking.
$bare = Start-Process -FilePath $env:NODE_EXE -ArgumentList @('-e', 'setTimeout(()=>{},60000)') -PassThru -NoNewWindow
$cases.bareRefused = $false
try { Stop-ProcessTree $bare 5000 } catch { $cases.bareRefused = $true }
$bare.Kill($true)

# The wait ends with $null when the installer exits first or the deadline passes.
$quick = Start-Process -FilePath $env:NODE_EXE -ArgumentList @('-e', 'process.exit(0)') -PassThru -NoNewWindow
$null = $quick.Handle
$quickTree = New-ProcessTree $quick
$cases.exited = Wait-InstallerState $quickTree 15000 100 { $null }
Close-ProcessTree $quickTree
$slow = Start-Process -FilePath $env:NODE_EXE -ArgumentList @('-e', 'setTimeout(()=>{},60000)') -PassThru -NoNewWindow
$null = $slow.Handle
$slowTree = New-ProcessTree $slow
$clock = [Diagnostics.Stopwatch]::StartNew()
$cases.timedOut = Wait-InstallerState $slowTree 600 100 { $null }
$cases.timeoutMs = $clock.ElapsedMilliseconds
Stop-ProcessTree $slowTree 5000
Close-ProcessTree $slowTree
$cases | ConvertTo-Json -Compress -Depth 4
`,
        { ORPHAN_DIR: dir },
      )
      assert.equal(out.tracked.ready, true)
      assert.equal(out.tracked.tracked, true, 'the orphaned grandchild must stay in the tree')
      assert.equal(out.tracked.killFailure, null)
      assert.equal(out.tracked.gcAlive, false, 'the orphaned grandchild must be killed')
      assert.equal(out.tracked.installerExited, true)
      assert.equal(out.lateTracked, false, 'the scenario must hide the orphan from a late tree')
      assert.equal(out.lateGcAlive, true)
      assert.equal(out.bareRefused, true)
      assert.equal(out.exited, null)
      assert.equal(out.timedOut, null)
      assert.ok(out.timeoutMs < 600 + 5000, `deadline overrun: ${out.timeoutMs}ms`)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }

    // Every installer wait and kill uses the tree tracked since discovery, and
    // installer-killed is recorded only after the verified kill of that tree.
    const discovered = winDesktop.indexOf(
      "if (-not $installer) { Fail 'the update did not start an installer' }",
    )
    const treeCreated = winDesktop.indexOf(
      '$installerTree = New-ProcessTree $installer',
      discovered,
    )
    assert.ok(
      discovered > 0 && treeCreated > discovered,
      'the tree must start right after discovery',
    )
    assert.ok(
      treeCreated < winDesktop.indexOf("Step 'installer-started'", discovered),
      'tracking must start before anything else runs',
    )
    assert.doesNotMatch(winDesktop, /Stop-ProcessTree(Status)?\s+\$installer\b(?!Tree)/)
    assert.doesNotMatch(winDesktop, /Wait-InstallerExit\s+\$installer\b(?!Tree)/)
    const killStart = winDesktop.indexOf("if ($Fault -eq 'kill-installer' -and $installer)")
    const killBody = winDesktop.slice(
      killStart,
      winDesktop.indexOf("} elseif ($Fault -eq 'block-start'", killStart),
    )
    assert.match(killBody, /Wait-InstallerState\s+\$installerTree\b/)
    assert.doesNotMatch(killBody, /Start-Sleep/, 'every poll must also update the tree')
    const kill = killBody.indexOf('Stop-ProcessTree $installerTree')
    assert.ok(kill > 0 && kill < killBody.indexOf("Step 'installer-killed'"))
    const blockStart = winDesktop.indexOf("} elseif ($Fault -eq 'block-start' -and $installer)")
    const blockBody = winDesktop.slice(
      blockStart,
      winDesktop.indexOf('} elseif ($installer)', blockStart),
    )
    assert.doesNotMatch(blockBody, /Start-Sleep/, 'every poll must also update the tree')
    const finallyBlock = winDesktop.slice(winDesktop.lastIndexOf('} finally {'))
    assert.match(finallyBlock, /Close-ProcessTree\s+\$installerTree\b/)
  },
)
