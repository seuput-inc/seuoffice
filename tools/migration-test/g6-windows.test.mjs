import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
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
  assert.match(winDesktop, /WaitForExit\(\$timeoutMs\)/)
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
  assert.match(finallyBlock, /Remove-Item\b[\s\S]*\$script:workDir/)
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
  assert.match(killBody, /WaitForExit\(30000\)/)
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
  const waitExitIdx = killBody.indexOf('WaitForExit(30000)')
  assert.ok(waitExitIdx > 0)
  const afterWait = killBody.slice(waitExitIdx)
  // Must re-read RunOnce from registry AFTER WaitForExit and run the validated registered command, not hardcoded `& cmd.exe /c $script`.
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
