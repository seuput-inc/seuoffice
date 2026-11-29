import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

const script = readFileSync(join(import.meta.dirname, 'g6-windows.ps1'), 'utf8')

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
