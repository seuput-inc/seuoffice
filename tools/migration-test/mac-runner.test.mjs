import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'

const macRunnerPath = join(import.meta.dirname, 'mac-runner.sh')
const macRunner = readFileSync(macRunnerPath, 'utf8')

function extractFunction(source, name) {
  const start = source.indexOf(`${name}() {`)
  assert.notEqual(start, -1, `function ${name} not found in mac-runner.sh`)
  const end = source.indexOf('\n}', start)
  assert.notEqual(end, -1, `end of function ${name} not found in mac-runner.sh`)
  return source.slice(start, end + 2)
}

test('mac-runner.sh clears ad-hoc Safe Storage keychain items after swap relaunches so the next ad-hoc hop never hits SecurityAgent', () => {
  const fn = extractFunction(macRunner, 'clear_adhoc_keychain_items')
  assert.match(fn, /seuoffice Safe Storage/)
  assert.match(fn, /SeuOffice Safe Storage/)
  assert.match(fn, /security delete-generic-password -s/)

  // Must run after `stop_app "$mode-updated"` (before the second update launches a new ad-hoc CDHash)
  const afterModeUpdated = macRunner.indexOf('stop_app "$mode-updated"')
  const beforeChecked = macRunner.indexOf('result "[$mode] updated to $to_version"')
  assert.notEqual(afterModeUpdated, -1)
  assert.notEqual(beforeChecked, -1)
  assert.match(
    macRunner.slice(afterModeUpdated, beforeChecked),
    /\bclear_adhoc_keychain_items\b/,
    'must clear ad-hoc keychain items after first-hop swap relaunch stops',
  )

  // Must also clean up after second-hop swap relaunch stops.
  const afterSecondUpdated = macRunner.indexOf('stop_app second-updated')
  const secondResult = macRunner.indexOf('result "second update checked $next_version"')
  assert.notEqual(afterSecondUpdated, -1)
  assert.notEqual(secondResult, -1)
  assert.match(
    macRunner.slice(afterSecondUpdated, secondResult),
    /\bclear_adhoc_keychain_items\b/,
    'must clear ad-hoc keychain items after second-hop swap relaunch stops',
  )
})

test('clear_adhoc_keychain_items deletes repeated entries and succeeds when none exist', (t) => {
  if (process.platform === 'win32') return
  const fn = extractFunction(macRunner, 'clear_adhoc_keychain_items')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-keychain-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const bin = join(root, 'bin')
  const stateDir = join(root, 'state')
  const logFile = join(root, 'security.log')
  mkdirSync(bin)
  mkdirSync(stateDir)
  writeFileSync(join(stateDir, 'seuoffice Safe Storage'), '2')
  writeFileSync(join(stateDir, 'SeuOffice Safe Storage'), '1')
  writeFileSync(logFile, '')

  const securityStub = join(bin, 'security')
  writeFileSync(
    securityStub,
    `#!/bin/sh
set -eu
printf '%s\\n' "$*" >> "${logFile}"
if [ "$1" = "delete-generic-password" ] && [ "$2" = "-s" ]; then
  f="${stateDir}/$3"
  if [ -f "$f" ]; then
    n=$(cat "$f")
    if [ "$n" -gt 0 ]; then
      echo $((n - 1)) > "$f"
      exit 0
    fi
  fi
  exit 44
fi
exit 1
`,
  )
  chmodSync(securityStub, 0o755)

  const res = spawnSync(
    '/bin/bash',
    ['-euo', 'pipefail', '-c', `${fn}\nclear_adhoc_keychain_items`],
    {
      encoding: 'utf8',
      env: { ...process.env, PATH: `${bin}:${process.env.PATH ?? ''}` },
    },
  )
  assert.equal(res.status, 0, res.stderr)
  assert.equal(readFileSync(join(stateDir, 'seuoffice Safe Storage'), 'utf8').trim(), '0')
  assert.equal(readFileSync(join(stateDir, 'SeuOffice Safe Storage'), 'utf8').trim(), '0')

  // Second invocation with 0 items remaining must still exit 0 cleanly.
  const resEmpty = spawnSync(
    '/bin/bash',
    ['-euo', 'pipefail', '-c', `${fn}\nclear_adhoc_keychain_items`],
    {
      encoding: 'utf8',
      env: { ...process.env, PATH: `${bin}:${process.env.PATH ?? ''}` },
    },
  )
  assert.equal(resEmpty.status, 0, resEmpty.stderr)
})

test('mac-runner.sh explicitly excludes ad-hoc/mock keychain runs from real keychain continuity evidence in receipt and summary', () => {
  assert.match(
    macRunner,
    /keychain-continuity: EXCLUDED \(ad-hoc\/mock only; Developer ID signed build required/,
    'result.txt summary must explicitly note ad-hoc/mock keychain exclusion',
  )
  assert.match(
    macRunner,
    /excludedFromRealKeychainEvidence:\s*true/,
    'result.json must explicitly flag excludedFromRealKeychainEvidence: true',
  )
  assert.match(
    macRunner,
    /real-macos-keychain-continuity/,
    'result.json must list real-macos-keychain-continuity in exclusions',
  )
})
