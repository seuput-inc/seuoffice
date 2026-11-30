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

test('mac_ui_check and mac_ui_update fail closed inside if ! conditions when AX fails or candidate fixture/keychain password is missing (P0-2)', (t) => {
  if (process.platform === 'win32') return
  const fnCheck = extractFunction(macRunner, 'mac_ui_check')
  const fnUpdate = extractFunction(macRunner, 'mac_ui_update')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-ui-check-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))

  const binDir = join(root, 'bin')
  const hereDir = join(root, 'here')
  const udDir = join(root, 'ud')
  mkdirSync(binDir)
  mkdirSync(hereDir)
  mkdirSync(udDir)

  const docPath = join(root, 'migration-test.docx')
  const fixturePath = join(root, 'fixture.json')
  const pwPath = join(root, 'g6-keychain.pw')
  writeFileSync(docPath, 'doc')
  writeFileSync(fixturePath, '{}')
  writeFileSync(pwPath, 'secret-pw\n')

  // Stub node so g6-profile.mjs verify exits with $NODE_VERIFY_RC (default 0).
  const nodeStub = join(binDir, 'node')
  writeFileSync(
    nodeStub,
    `#!/bin/sh
exit "\${NODE_VERIFY_RC:-0}"
`,
  )
  chmodSync(nodeStub, 0o755)

  // Stub mac-ui binary exiting with $AX_RC.
  const uiStub = join(root, 'mac-ui')
  writeFileSync(
    uiStub,
    `#!/bin/sh
exit "\${AX_RC:-0}"
`,
  )
  chmodSync(uiStub, 0o755)

  const runHarness = (snippet, envExtra = {}) =>
    spawnSync(
      '/bin/bash',
      [
        '-euo',
        'pipefail',
        '-c',
        `
result() { printf '%s\\n' "$1"; }
build_mac_ui_driver() { return "\${BUILD_RC:-0}"; }
mac_ui_bin="${uiStub}"
app_pid=12345
here="${hereDir}"
ud="${udDir}"
to_receipt="\${TO_RECEIPT:-}"
unmodified_mode="\${UNMODIFIED_MODE:-false}"
keychain_pw_file="\${KEYCHAIN_PW_FILE:-}"
${fnCheck}
${fnUpdate}
${snippet}
`,
      ],
      {
        encoding: 'utf8',
        env: {
          ...process.env,
          PATH: `${binDir}:${process.env.PATH ?? ''}`,
          ...envExtra,
        },
      },
    )

  // 1. AX failure inside `if ! mac_ui_check ...` must NOT be masked as exit 0 when g6-profile succeeds.
  const axFailCandidate = runHarness(
    `if ! mac_ui_check "${docPath}" "0.13.0" "${fixturePath}"; then echo "CAUGHT_FAILURE"; exit 0; fi; echo "MASKED_SUCCESS"; exit 1`,
    { UNMODIFIED_MODE: 'true', KEYCHAIN_PW_FILE: pwPath, AX_RC: '3', NODE_VERIFY_RC: '0' },
  )
  assert.equal(axFailCandidate.status, 0, axFailCandidate.stderr + axFailCandidate.stdout)
  assert.match(axFailCandidate.stdout, /CAUGHT_FAILURE/)

  // 2. AX failure inside `if ! mac_ui_check ...` when fixture is absent (non-candidate mode) must NOT be masked as exit 0.
  const axFailNoFixture = runHarness(
    `if ! mac_ui_check "${docPath}" "0.13.0" ""; then echo "CAUGHT_FAILURE"; exit 0; fi; echo "MASKED_SUCCESS"; exit 1`,
    { UNMODIFIED_MODE: 'false', TO_RECEIPT: '', AX_RC: '1' },
  )
  assert.equal(axFailNoFixture.status, 0, axFailNoFixture.stderr + axFailNoFixture.stdout)
  assert.match(axFailNoFixture.stdout, /CAUGHT_FAILURE/)

  // 3. Candidate mode with missing fixture must fail explicitly even when AX succeeds.
  const missingFixture = runHarness(
    `if ! mac_ui_check "${docPath}" "0.13.0" "${root}/missing-fixture.json"; then echo "CAUGHT_MISSING_FIXTURE"; exit 0; fi; exit 1`,
    { UNMODIFIED_MODE: 'true', KEYCHAIN_PW_FILE: pwPath, AX_RC: '0' },
  )
  assert.equal(missingFixture.status, 0, missingFixture.stderr + missingFixture.stdout)
  assert.match(missingFixture.stdout, /missing candidate profile fixture/)
  assert.match(missingFixture.stdout, /CAUGHT_MISSING_FIXTURE/)

  // 4. Candidate mode with missing keychain password file must fail explicitly even when AX succeeds.
  const missingPw = runHarness(
    `if ! mac_ui_check "${docPath}" "0.13.0" "${fixturePath}"; then echo "CAUGHT_MISSING_PW"; exit 0; fi; exit 1`,
    { TO_RECEIPT: '/tmp/receipt.json', KEYCHAIN_PW_FILE: `${root}/missing.pw`, AX_RC: '0' },
  )
  assert.equal(missingPw.status, 0, missingPw.stderr + missingPw.stdout)
  assert.match(missingPw.stdout, /missing candidate keychain password file/)
  assert.match(missingPw.stdout, /CAUGHT_MISSING_PW/)

  // 5. Candidate mode with AX=0 + fixture + pw + verify=0 passes, and verify=1 fails.
  const allPass = runHarness(
    `if ! mac_ui_check "${docPath}" "0.13.0" "${fixturePath}"; then exit 1; fi; echo "PASSED"`,
    { UNMODIFIED_MODE: 'true', KEYCHAIN_PW_FILE: pwPath, AX_RC: '0', NODE_VERIFY_RC: '0' },
  )
  assert.equal(allPass.status, 0, allPass.stderr + allPass.stdout)
  assert.match(allPass.stdout, /PASSED/)

  const verifyFail = runHarness(
    `if ! mac_ui_check "${docPath}" "0.13.0" "${fixturePath}"; then echo "CAUGHT_VERIFY_FAIL"; exit 0; fi; exit 1`,
    { UNMODIFIED_MODE: 'true', KEYCHAIN_PW_FILE: pwPath, AX_RC: '0', NODE_VERIFY_RC: '1' },
  )
  assert.equal(verifyFail.status, 0, verifyFail.stderr + verifyFail.stdout)
  assert.match(verifyFail.stdout, /CAUGHT_VERIFY_FAIL/)

  // 6. mac_ui_update propagates both build and AX failures inside `if ! mac_ui_update ...`.
  const updateFail = runHarness(
    `if ! mac_ui_update "0.13.0" "0.13.1"; then echo "CAUGHT_UPDATE_FAIL"; exit 0; fi; exit 1`,
    { AX_RC: '3' },
  )
  assert.equal(updateFail.status, 0, updateFail.stderr + updateFail.stdout)
  assert.match(updateFail.stdout, /CAUGHT_UPDATE_FAIL/)
})

test('mac-runner.sh stores temporary TLS keys and keychain password outside artifact output dir and cleans them in EXIT trap (P1-2)', () => {
  assert.match(macRunner, /secrets_dir="\$RUNNER_TEMP\/g6-secrets-\$\$"/)
  assert.match(macRunner, /keychain_pw_file="\$secrets_dir\/g6-keychain\.pw"/)
  assert.match(macRunner, /local tls_dir="\$secrets_dir\/proxy-tls"/)
  assert.doesNotMatch(macRunner, /\$out\/proxy-tls/)
  assert.doesNotMatch(macRunner, /\$out\/g6-keychain\.pw/)
  assert.match(macRunner, /trap '.*cleanup_proxy_tls; cleanup_secrets;.*' EXIT/)
})

test('ensure_g6_keychain_pw uses -A ACL (never -T "$app") and is re-seeded after clear_adhoc_keychain_items before every candidate launch', (t) => {
  if (process.platform === 'win32') return
  const fnEnsureDir = extractFunction(macRunner, 'ensure_secrets_dir')
  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnKeychain = extractFunction(macRunner, 'ensure_g6_keychain_pw')

  // Never bind the disposable runner keychain item to Electron's CDHash via -T.
  const nonCommentLines = fnKeychain
    .split('\n')
    .filter((line) => !line.trimStart().startsWith('#'))
    .join('\n')
  assert.doesNotMatch(nonCommentLines, /-T\b/)
  assert.match(
    nonCommentLines,
    /add-generic-password -s "seuoffice Safe Storage" -a "seuoffice Key" -A -w/,
  )

  // Must re-seed after clear_adhoc_keychain_items before start_candidate_app in both Hop 1 and Hop 2.
  const hop1Updated = macRunner.indexOf('result "[$mode] updated to $to_version"')
  const hop1Start = macRunner.indexOf('start_candidate_app', hop1Updated)
  assert.notEqual(hop1Updated, -1)
  assert.notEqual(hop1Start, -1)
  assert.match(
    macRunner.slice(hop1Updated, hop1Start),
    /\bensure_g6_keychain_pw\b/,
    'must re-seed -A keychain item before Hop 1 candidate check launch',
  )

  const hop2Clear = macRunner.indexOf('stop_app second-updated')
  const hop2Start = macRunner.indexOf('start_candidate_app', hop2Clear)
  assert.notEqual(hop2Clear, -1)
  assert.notEqual(hop2Start, -1)
  assert.match(
    macRunner.slice(hop2Clear, hop2Start),
    /\bensure_g6_keychain_pw\b/,
    'must re-seed -A keychain item before Hop 2 candidate check launch',
  )

  // Behavioral check: stub security and verify delete + stdin piped to `security -i` uses -A with the stored password.
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-keychain-acl-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  const secretsDir = join(root, 'secrets')
  const pwFile = join(secretsDir, 'g6-keychain.pw')
  const argsLog = join(root, 'security-args.log')
  const stdinLog = join(root, 'security-stdin.log')
  mkdirSync(binDir)

  const securityStub = join(binDir, 'security')
  writeFileSync(
    securityStub,
    `#!/bin/sh
set -eu
printf '%s\\n' "$*" >> "${argsLog}"
if [ "$1" = "-i" ]; then
  cat >> "${stdinLog}"
fi
exit 0
`,
  )
  chmodSync(securityStub, 0o755)

  const res = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
secrets_dir="${secretsDir}"
keychain_pw_file="${pwFile}"
${fnEnsureDir}
${fnTimeout}
${fnKeychain}
ensure_g6_keychain_pw
`,
    ],
    {
      encoding: 'utf8',
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
    },
  )
  assert.equal(res.status, 0, res.stderr + res.stdout)
  const pw = readFileSync(pwFile, 'utf8').trim()
  assert.ok(pw.length >= 16, 'expected generated base64 password')
  const argsLines = readFileSync(argsLog, 'utf8').trim().split('\n')
  assert.equal(argsLines[0], 'delete-generic-password -s seuoffice Safe Storage -a seuoffice Key')
  assert.equal(argsLines[1], '-i')
  const stdinContent = readFileSync(stdinLog, 'utf8').trim()
  assert.equal(
    stdinContent,
    `add-generic-password -s "seuoffice Safe Storage" -a "seuoffice Key" -A -w "${pw}"`,
  )
})

test('EXIT trap stops feed server first, bounds hanging sudo/security cleanup, and never relaunches a stopped app', (t) => {
  if (process.platform === 'win32') return
  assert.match(
    macRunner,
    /trap 'stop_feed_server; force_stop; cleanup_proxy_tls; cleanup_secrets; cleanup_work' EXIT/,
  )

  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnStopFeed = extractFunction(macRunner, 'stop_feed_server')
  const fnCleanupTls = extractFunction(macRunner, 'cleanup_proxy_tls')
  const fnCleanupSecrets = extractFunction(macRunner, 'cleanup_secrets')
  const fnCleanupWork = extractFunction(macRunner, 'cleanup_work')
  const fnForceStop = extractFunction(macRunner, 'force_stop')

  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-exit-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  const secretsDir = join(root, 'secrets')
  const workDir = join(root, 'work')
  const caFile = join(secretsDir, 'ca.pem')
  const markerFile = join(root, 'ask-quit-called')
  mkdirSync(binDir)
  mkdirSync(secretsDir)
  mkdirSync(workDir)
  writeFileSync(caFile, 'dummy-ca\n')

  // Stub sudo to hang for 60 seconds, simulating a wedged SecurityAgent/authd dialog.
  const sudoStub = join(binDir, 'sudo')
  writeFileSync(
    sudoStub,
    `#!/bin/sh
sleep 60
`,
  )
  chmodSync(sudoStub, 0o755)

  const startedAt = Date.now()
  const res = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
app="/nonexistent/SeuOffice.app"
secrets_dir="${secretsDir}"
work_dir="${workDir}"
proxy_ca="${caFile}"
proxy_ca_installed=true
CLEANUP_PROXY_TLS_TIMEOUT=1
ask_quit() { echo called > "${markerFile}"; }
wait_until() { return 0; }
clear_adhoc_keychain_items() { :; }
${fnTimeout}
${fnStopFeed}
${fnForceStop}
${fnCleanupTls}
${fnCleanupSecrets}
${fnCleanupWork}
sleep 60 >/dev/null 2>&1 </dev/null &
feed=$!
trap 'stop_feed_server; force_stop; cleanup_proxy_tls; cleanup_secrets; cleanup_work' EXIT
echo "FEED_PID=$feed"
exit 1
`,
    ],
    {
      encoding: 'utf8',
      timeout: 15000,
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
    },
  )
  const elapsedMs = Date.now() - startedAt
  assert.equal(res.status, 1, res.stderr + res.stdout)
  assert.ok(elapsedMs < 10000, `EXIT trap hung too long (${elapsedMs}ms)`)

  const feedPidMatch = res.stdout.match(/FEED_PID=(\d+)/)
  assert.ok(feedPidMatch, `missing FEED_PID in stdout: ${res.stdout}`)
  const feedPid = Number(feedPidMatch[1])
  assert.throws(() => process.kill(feedPid, 0), 'feed process must be killed by EXIT trap')
  assert.throws(
    () => readFileSync(markerFile),
    'force_stop must not invoke ask_quit when app is not running',
  )
  assert.throws(() => readFileSync(caFile), 'cleanup_secrets must delete secrets_dir')
  assert.throws(() => readFileSync(workDir), 'cleanup_work must delete work_dir')
})

test('mac-runner.sh keeps downloaded release archives and feed zips outside artifact output dir and downloads only the requested channel', () => {
  assert.match(macRunner, /work_dir="\$RUNNER_TEMP\/migration-work-\$\$"/)
  assert.doesNotMatch(macRunner, /\$out\/from["'\s/]/)
  assert.doesNotMatch(macRunner, /\$out\/feed["'\s/]/)
  assert.doesNotMatch(macRunner, /\$out\/feed-next["'\s/]/)
  assert.doesNotMatch(macRunner, /\$out\/mac-ui["'\s./]/)
  assert.doesNotMatch(macRunner, /\$out\/g6-project-/)
  assert.doesNotMatch(macRunner, /--pattern 'SeuOffice-\*-arm64-mac\*\.zip'/)
  assert.match(
    macRunner,
    /gh release download "\$from" .*--dir "\$work_dir\/from" --pattern "\$from_pattern"/,
  )
})
