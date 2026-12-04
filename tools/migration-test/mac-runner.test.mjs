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

// The root-side script privileged steps run under sudo (a variable, not a function).
const boundedGroupSh = macRunner.match(/^bounded_group_sh='[\s\S]*?^'$/m)?.[0] ?? ''

// A sudo that runs the command as is, except that the privileged step's
// /bin/sh runs as bash in POSIX mode, which is what /bin/sh is on macOS. Its
// job control (set -m) gives the bounded command and its watcher process
// groups of their own. Debian's /bin/sh (dash) turns job control off without
// a terminal, so on Linux runners the watcher was never killed early and
// every privileged step waited out its whole inner deadline.
const sudoPassthroughStub = `#!/bin/sh
[ "$1" = "-n" ] && shift
[ "$1" = /bin/sh ] && { shift; exec /bin/bash --posix "$@"; }
exec "$@"
`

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
if [ "$1" = "find-generic-password" ] && [ "$2" = "-s" ]; then
  f="${stateDir}/$3"
  if [ -f "$f" ] && [ "$(cat "$f")" -gt 0 ]; then
    exit 0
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
  const fnBounded = extractFunction(macRunner, 'run_bounded')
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
timeout_failed=
run_with_timeout() { shift; "$@"; }
${fnBounded}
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

test('ensure_g6_keychain_pw uses -A ACL (never -T "$app") and is re-seeded after clear_adhoc_keychain_items before every candidate launch', () => {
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
})

// Runs 46357919847, 46547640609: the candidate blocked on a SecurityAgent
// password prompt for the synthetic item. Run 46552185257 showed why: an item
// `security` adds to the runner's login keychain carries the partition list
// "apple-tool:" even with -A, so no ad hoc signed app reads it without the
// prompt. The stub keychain below models that: an item in the login keychain
// is refused to the ad hoc reader, an item in the run's own keychain is not.
function keychainHarness(t, { partitionEverywhere = false } = {}) {
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-keychain-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  const state = join(root, 'state')
  const secretsDir = join(root, 'secrets')
  const workDir = join(root, 'work')
  mkdirSync(binDir)
  mkdirSync(state)
  const login = join(root, 'login.keychain-db')
  writeFileSync(join(state, 'search'), `    "${login}"\n`)
  // two leftover items of the name, as earlier hops can leave
  writeFileSync(join(state, 'items'), '2')
  writeStub(
    join(binDir, 'security'),
    `#!/bin/bash
set -u
S="${state}"
printf '%s\\n' "$*" >> "$S/argv"
case "$1" in
  list-keychains)
    if [ "\${4:-}" = "-s" ]; then
      shift 4
      : > "$S/search"
      for k in "$@"; do printf '    "%s"\\n' "$k" >> "$S/search"; done
    else
      cat "$S/search"
    fi ;;
  set-keychain-settings) [ -f "$2" ] ;;
  delete-generic-password)
    n=$(cat "$S/items")
    [ "$n" -gt 0 ] || exit 44
    echo $((n - 1)) > "$S/items" ;;
  delete-keychain)
    rm -f "$2"
    grep -vF "$2" "$S/search" > "$S/search.new" || true
    mv "$S/search.new" "$S/search" ;;
  -i)
    while IFS= read -r line; do
      printf '%s\\n' "$line" >> "$S/stdin"
      eval "set -- $line"
      case "$1" in
        create-keychain) : > "$4" ;;
        unlock-keychain) [ -f "$4" ] || exit 1 ;;
        add-generic-password)
          echo 1 > "$S/items"
          printf '%s' "$8" > "$S/item-pw"
          # no keychain named: the default keychain, the login one
          printf '%s' "\${9:-${login}}" > "$S/item-in" ;;
      esac
    done ;;
  *) exit 1 ;;
esac
`,
  )
  // the ad hoc reader: refused (the prompt it would get) when the item sits in
  // a keychain with a partition list
  writeStub(
    join(binDir, 'swiftc'),
    `#!/bin/bash
out=
while [ $# -gt 0 ]; do [ "$1" = -o ] && out=$2; shift; done
cat > "$out" <<'READER'
#!/bin/bash
S="${state}"
in=$(cat "$S/item-in" 2>/dev/null)
if [ ! -f "$S/item-in" ] || [ "$in" = "${login}" ] || [ "${partitionEverywhere}" = true ]; then
  echo "keychain reader: status -25293" >&2; exit 1
fi
[ "$(cat)" = "$(cat "$S/item-pw")" ] || exit 2
READER
chmod 755 "$out"
`,
  )
  writeStub(join(binDir, 'codesign'), '#!/bin/sh\nexit 0\n')
  const fns = [
    'path_absent',
    'run_with_timeout',
    'run_bounded',
    'ensure_secrets_dir',
    'make_g6_secret',
    'read_keychain_search',
    'ensure_g6_runner_keychain',
    'check_g6_keychain_item',
    'ensure_g6_keychain_pw',
    'cleanup_g6_keychain',
  ].map((name) => extractFunction(macRunner, name))
  const decls = macRunner.match(/^g6_keychain=[\s\S]*?^g6_keychain_reader=$/m)?.[0]
  assert.ok(decls, 'runner keychain declarations not found')
  const prelude = `
secrets_dir="${secretsDir}"
work_dir="${workDir}"
keychain_pw_file="$secrets_dir/g6-keychain.pw"
timeout_failed=
cleanup_failed=
result() { printf '%s\\n' "$1"; }
${decls}
${fns.join('\n')}
`
  const run = (body) =>
    runStrict(`${prelude}\n${body}`, { env: { PATH: `${binDir}:${process.env.PATH ?? ''}` } })
  const read = (name) => readFileSync(join(state, name), 'utf8')
  return { run, read, login, secretsDir }
}

test('ensure_g6_keychain_pw seeds the -A item in a keychain of its own that an ad hoc app reads without a prompt, and cleanup restores the search list', (t) => {
  if (process.platform === 'win32') return
  const { run, read, login, secretsDir } = keychainHarness(t)
  const kc = join(secretsDir, 'g6-runner.keychain-db')
  const res = run(`
ensure_g6_keychain_pw
ensure_g6_keychain_pw
cleanup_g6_keychain
cleanup_g6_keychain
echo "CLEANUP=$cleanup_failed"
`)
  assert.equal(res.status, 0, res.stderr + res.stdout)
  const pw = readFileSync(join(secretsDir, 'g6-keychain.pw'), 'utf8').trim()
  const kcpw = readFileSync(join(secretsDir, 'g6-runner-keychain.pw'), 'utf8').trim()
  const stdin = read('stdin').trim().split('\n')
  assert.equal(
    stdin.filter((l) => l.startsWith('create-keychain ')).length,
    1,
    'one keychain for the run',
  )
  assert.equal(stdin[0], `create-keychain -p "${kcpw}" "${kc}"`)
  const adds = stdin.filter((l) => l.startsWith('add-generic-password '))
  assert.equal(adds.length, 2)
  for (const add of adds) {
    assert.equal(
      add,
      `add-generic-password -s "seuoffice Safe Storage" -a "seuoffice Key" -A -w "${pw}" "${kc}"`,
    )
  }
  assert.equal(read('item-in'), kc)
  // the leftovers were all removed before the first add
  assert.equal(read('items').trim(), '1')
  const argv = read('argv')
  assert.ok(!argv.includes(pw) && !argv.includes(kcpw), 'no password on argv')
  assert.match(argv, new RegExp(`list-keychains -d user -s ${kc} ${login}`))
  // cleanup: the keychain is gone and the list is the runner's own again
  assert.equal(read('search'), `    "${login}"\n`)
  assert.throws(() => readFileSync(kc))
  assert.match(res.stdout, /CLEANUP=\n/)
})

test('ensure_g6_keychain_pw fails before any candidate starts when the ad hoc reader would get a prompt', (t) => {
  if (process.platform === 'win32') return
  const { run } = keychainHarness(t, { partitionEverywhere: true })
  const res = run(`
if ensure_g6_keychain_pw; then echo UNEXPECTED_PASS; fi
cleanup_g6_keychain
`)
  assert.equal(res.status, 0, res.stderr + res.stdout)
  assert.doesNotMatch(res.stdout, /UNEXPECTED_PASS/)
  assert.match(
    res.stdout,
    /FAILED: an ad hoc signed app cannot read the synthetic Safe Storage item without a prompt/,
  )
  assert.match(res.stderr, /status -25293/)
})

test('EXIT trap stops feed server first, bounds hanging sudo/security cleanup, and never relaunches a stopped app', (t) => {
  if (process.platform === 'win32') return
  assert.match(
    macRunner,
    /trap '.*stop_feed_server; force_stop; (?:[^;']+; )*cleanup_g6_keychain; cleanup_proxy_tls; cleanup_secrets; cleanup_work;.*' EXIT/,
  )

  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnStopFeed = extractFunction(macRunner, 'stop_feed_server')
  const fnCaPresent = extractFunction(macRunner, 'proxy_ca_present')
  const fnCleanupTls = extractFunction(macRunner, 'cleanup_proxy_tls')
  const fnCleanupSecrets = extractFunction(macRunner, 'cleanup_secrets')
  const fnCleanupWork = extractFunction(macRunner, 'cleanup_work')
  const fnRemove = extractFunction(macRunner, 'remove_paths_verified')
  const fnFinish = extractFunction(macRunner, 'finish_exit')
  const fnForceStop = extractFunction(macRunner, 'force_stop')
  const fnCleanupKeychain = extractFunction(macRunner, 'cleanup_g6_keychain')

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
out="${root}"
secrets_dir="${secretsDir}"
work_dir="${workDir}"
proxy_ca="${caFile}"
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1="AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
proxy_ca_installed=true
cleanup_failed=
CLEANUP_PROXY_TLS_TIMEOUT=1
result() { printf '%s\\n' "$1"; }
ask_quit() { echo called > "${markerFile}"; }
wait_until() { return 0; }
clear_adhoc_keychain_items() { return 0; }
g6_keychain_created=false
g6_keychain_search=()
${boundedGroupSh}
${fnTimeout}
${fnStopFeed}
${fnForceStop}
${fnCleanupKeychain}
${fnCaPresent}
${fnCleanupTls}
${fnRemove}
${fnCleanupSecrets}
${fnCleanupWork}
${fnFinish}
sleep 60 >/dev/null 2>&1 </dev/null &
feed=$!
${macRunner.match(/^trap '.*' EXIT$/m)[0]}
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

test('P0: unmodified macOS runs unset SEUOFFICE_USER_DATA so Tauri uses the default WKWebView store matching g6-profile.mjs', (t) => {
  if (process.platform === 'win32') return

  // Both clean and unsaved scenarios use the real default profile + default WKWebView store,
  // with pre-flight absence checks and reset in between.
  assert.match(macRunner, /update_path clean "\$default_ud"/)
  assert.match(macRunner, /update_path unsaved "\$default_ud"/)
  assert.doesNotMatch(macRunner, /update_path clean "\$RUNNER_TEMP\/profile-clean"/)
  assert.match(macRunner, /default_webkit="\$HOME\/Library\/WebKit\/com\.seuput\.seuoffice"/)
  assert.match(macRunner, /unset SEUOFFICE_USER_DATA/)

  const fnAssertEnv = extractFunction(macRunner, 'assert_default_profile_env')
  const fnStartCandidate = extractFunction(macRunner, 'start_candidate_app')

  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-p0-env-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const fakeApp = join(root, 'SeuOffice.app')
  const macosDir = join(fakeApp, 'Contents', 'MacOS')
  const envOut = join(root, 'seen-env.txt')
  mkdirSync(macosDir, { recursive: true })
  writeFileSync(
    join(macosDir, 'SeuOffice'),
    `#!/bin/sh
printf 'SEUOFFICE_USER_DATA=[%s]\\n' "\${SEUOFFICE_USER_DATA:-}" > "${envOut}"
`,
  )
  chmodSync(join(macosDir, 'SeuOffice'), 0o755)

  // 1. In unmodified mode, start_candidate_app fails closed if SEUOFFICE_USER_DATA is still set.
  const leaked = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
result() { printf '%s\\n' "$1"; }
unmodified_mode=true
proxy_active=false
default_ud="/Users/runner/Library/Application Support/seuoffice"
ud="$default_ud"
app="${fakeApp}"
out="${root}"
export SEUOFFICE_USER_DATA="$default_ud"
${fnAssertEnv}
${fnStartCandidate}
start_candidate_app
`,
    ],
    { encoding: 'utf8' },
  )
  assert.notEqual(leaked.status, 0, 'must fail closed when SEUOFFICE_USER_DATA is set')
  assert.match(leaked.stdout, /SEUOFFICE_USER_DATA must be unset/)

  // 2. When unset on default_ud, candidate launches with empty SEUOFFICE_USER_DATA.
  const clean = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
result() { printf '%s\\n' "$1"; }
unmodified_mode=true
proxy_active=false
default_ud="/Users/runner/Library/Application Support/seuoffice"
ud="$default_ud"
app="${fakeApp}"
out="${root}"
unset SEUOFFICE_USER_DATA
${fnAssertEnv}
${fnStartCandidate}
start_candidate_app
wait "$app_pid"
`,
    ],
    { encoding: 'utf8' },
  )
  assert.equal(clean.status, 0, clean.stderr + clean.stdout)
  assert.equal(readFileSync(envOut, 'utf8').trim(), 'SEUOFFICE_USER_DATA=[]')
})

test('P1-1: keychain and CA cleanup verify absence and forbid silent PASS when residue or deletion errors occur', (t) => {
  if (process.platform === 'win32') return

  // Cleanup must run explicitly BEFORE `result passed` / `result.json`.
  const resultPassedIdx = macRunner.indexOf('run_passed=true')
  const secondCheckedIdx = macRunner.indexOf('result "second update checked $next_version"')
  assert.notEqual(resultPassedIdx, -1)
  assert.notEqual(secondCheckedIdx, -1)
  const prePassSection = macRunner.slice(secondCheckedIdx, resultPassedIdx)
  assert.match(prePassSection, /\bclear_adhoc_keychain_items\b/)
  assert.match(prePassSection, /\bcleanup_proxy_tls\b/)

  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnClearKc = extractFunction(macRunner, 'clear_adhoc_keychain_items')
  const fnCaPresent = extractFunction(macRunner, 'proxy_ca_present')
  const fnCleanupTls = extractFunction(macRunner, 'cleanup_proxy_tls')

  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-p1-1-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  const caFile = join(root, 'ca.pem')
  mkdirSync(binDir)
  writeFileSync(caFile, 'dummy-ca\n')

  // 1. Keychain stub where delete returns 44 but find-generic-password still reports residue (exit 0).
  const secResidue = join(binDir, 'security')
  writeFileSync(
    secResidue,
    `#!/bin/sh
if [ "$1" = "delete-generic-password" ]; then exit 44; fi
if [ "$1" = "find-generic-password" ]; then exit 0; fi
if [ "$1" = "find-certificate" ]; then
  echo "SHA-1 hash: DEADBEEFDEADBEEFDEADBEEFDEADBEEFDEADBEEF"
  echo "SeuOffice Migration Runner CA"
  exit 0
fi
if [ "$1" = "dump-trust-settings" ]; then
  echo "Cert 0: SeuOffice Migration Runner CA"
  exit 0
fi
exit 0
`,
  )
  chmodSync(secResidue, 0o755)

  const sudoOk = join(binDir, 'sudo')
  writeFileSync(sudoOk, sudoPassthroughStub)
  chmodSync(sudoOk, 0o755)

  // Keychain cleanup must fail non-zero and not mark adhoc_keychain_cleared=true.
  const kcFail = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
adhoc_keychain_cleared=false
cleanup_failed=
result() { printf '%s\\n' "$1"; }
${fnTimeout}
${fnClearKc}
if clear_adhoc_keychain_items; then echo "UNEXPECTED_PASS"; exit 0; fi
echo "CLEARED=$adhoc_keychain_cleared"
echo "FAILED_REASON=$cleanup_failed"
exit 42
`,
    ],
    {
      encoding: 'utf8',
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
    },
  )
  assert.equal(kcFail.status, 42, kcFail.stderr + kcFail.stdout)
  assert.match(kcFail.stdout, /FAILED: synthetic keychain cleanup failed/)
  assert.match(kcFail.stdout, /CLEARED=false/)

  // CA cleanup must fail non-zero when CA SHA-1/CN remains in System.keychain after removal.
  const caFail = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
proxy_ca="${caFile}"
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1="DEADBEEFDEADBEEFDEADBEEFDEADBEEFDEADBEEF"
proxy_ca_installed=true
cleanup_failed=
CLEANUP_PROXY_TLS_TIMEOUT=5
result() { printf '%s\\n' "$1"; }
${boundedGroupSh}
${fnTimeout}
${fnCaPresent}
${fnCleanupTls}
if cleanup_proxy_tls; then echo "UNEXPECTED_PASS"; exit 0; fi
echo "STILL_INSTALLED=$proxy_ca_installed"
exit 43
`,
    ],
    {
      encoding: 'utf8',
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
    },
  )
  assert.equal(caFail.status, 43, caFail.stderr + caFail.stdout)
  assert.match(caFail.stdout, /FAILED: temporary proxy CA cleanup failed/)
  assert.match(caFail.stdout, /STILL_INSTALLED=true/)

  // 2. When CA is genuinely absent from System.keychain and admin trust settings, cleanup_proxy_tls succeeds.
  writeFileSync(
    secResidue,
    `#!/bin/sh
if [ "$1" = "find-certificate" ]; then exit 0; fi
if [ "$1" = "dump-trust-settings" ]; then
  echo "SecTrustSettingsCopyCertificates: No Trust Settings were found." >&2
  exit 1
fi
exit 0
`,
  )
  chmodSync(secResidue, 0o755)
  const caPass = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
proxy_ca="${caFile}"
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1="DEADBEEFDEADBEEFDEADBEEFDEADBEEFDEADBEEF"
proxy_ca_installed=true
cleanup_failed=
CLEANUP_PROXY_TLS_TIMEOUT=5
result() { printf '%s\\n' "$1"; }
${boundedGroupSh}
${fnTimeout}
${fnCaPresent}
${fnCleanupTls}
cleanup_proxy_tls
echo "INSTALLED=$proxy_ca_installed"
`,
    ],
    {
      encoding: 'utf8',
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
    },
  )
  assert.equal(caPass.status, 0, caPass.stderr + caPass.stdout)
  assert.match(caPass.stdout, /INSTALLED=false/)
})

test('P1-2: run_with_timeout kills entire detached process tree and setup_proxy_tls bounds hanging CA install', (t) => {
  if (process.platform === 'win32') return

  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnEnsureSecrets = extractFunction(macRunner, 'ensure_secrets_dir')
  const fnSetupTls = extractFunction(macRunner, 'setup_proxy_tls')
  const fnBounded = extractFunction(macRunner, 'run_bounded')

  assert.match(fnTimeout, /detached:\s*true/)
  assert.match(fnTimeout, /process\.kill\(-child\.pid/)
  assert.match(fnSetupTls, /run_with_timeout/)
  assert.match(fnSetupTls, /sudo -n/)

  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-p1-2-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const grandchildPidFile = join(root, 'gc.pid')

  // 1. run_with_timeout must kill a grandchild spawned inside a subshell on timeout.
  const treeRes = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
${fnTimeout}
rc=0
run_with_timeout 1 /bin/sh -c 'sleep 60 & echo $! > "${grandchildPidFile}"; wait' || rc=$?
echo "RC=$rc"
`,
    ],
    { encoding: 'utf8', timeout: 10000 },
  )
  assert.equal(treeRes.status, 0, treeRes.stderr + treeRes.stdout)
  assert.match(treeRes.stdout, /RC=124/)
  const gcPid = Number(readFileSync(grandchildPidFile, 'utf8').trim())
  assert.ok(Number.isInteger(gcPid) && gcPid > 0)
  // Give the OS a moment to reap SIGKILLed process group members.
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 200)
  assert.throws(
    () => process.kill(gcPid, 0),
    'grandchild process must be terminated with process group',
  )

  // 2. setup_proxy_tls must fail cleanly within seconds if sudo add-trusted-cert hangs.
  const binDir = join(root, 'bin')
  const secretsDir = join(root, 'secrets')
  mkdirSync(binDir)
  const sudoHang = join(binDir, 'sudo')
  writeFileSync(
    sudoHang,
    `#!/bin/sh
sleep 60
`,
  )
  chmodSync(sudoHang, 0o755)

  const startedAt = Date.now()
  const setupRes = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `
secrets_dir="${secretsDir}"
proxy_ca=
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1=
proxy_cert=
proxy_key=
proxy_ca_installed=false
SETUP_PROXY_TLS_TIMEOUT=1
timeout_failed=
result() { printf '%s\\n' "$1"; }
${boundedGroupSh}
${fnEnsureSecrets}
${fnTimeout}
${fnBounded}
${fnSetupTls}
if setup_proxy_tls; then echo "UNEXPECTED_PASS"; exit 0; fi
echo "TIMED_OUT_CLEANLY installed=$proxy_ca_installed sha1=$proxy_ca_sha1"
exit 44
`,
    ],
    {
      encoding: 'utf8',
      timeout: 15000,
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
    },
  )
  const elapsedMs = Date.now() - startedAt
  assert.equal(setupRes.status, 44, setupRes.stderr + setupRes.stdout)
  assert.ok(elapsedMs < 10000, `setup_proxy_tls hung too long (${elapsedMs}ms)`)
  assert.match(setupRes.stdout, /FAILED: timed out or failed installing temporary proxy CA/)
  assert.match(setupRes.stdout, /TIMED_OUT_CLEANLY installed=true sha1=[0-9A-F]{40}/)
})

// Runs a bash snippet under the same strict options as mac-runner.sh.
function runStrict(script, { env = {}, timeout = 20000 } = {}) {
  return spawnSync('/bin/bash', ['-euo', 'pipefail', '-c', script], {
    encoding: 'utf8',
    timeout,
    env: { ...process.env, ...env },
  })
}

function sleepMs(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms)
}

function isAlive(pid) {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

function waitDead(pid, ms = 2000) {
  const end = Date.now() + ms
  while (isAlive(pid) && Date.now() < end) sleepMs(50)
  return !isAlive(pid)
}

function writeStub(path, body) {
  writeFileSync(path, body)
  chmodSync(path, 0o755)
}

test('P1-a: proxy_ca_present reports a residual CA found early in a long trust or certificate listing', (t) => {
  if (process.platform === 'win32') return
  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnCaPresent = extractFunction(macRunner, 'proxy_ca_present')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-ca-long-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  mkdirSync(binDir)
  const filler = join(root, 'filler.txt')
  writeFileSync(filler, 'Cert 1: Some Other Root Certificate Authority Entry\n'.repeat(40000))
  const harness = `
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1="DEADBEEFDEADBEEFDEADBEEFDEADBEEFDEADBEEF"
${fnTimeout}
${fnCaPresent}
if proxy_ca_present; then echo PRESENT; else echo ABSENT; fi
`
  const env = { PATH: `${binDir}:${process.env.PATH ?? ''}` }

  // The CA name heads a megabyte of admin trust settings; System.keychain has no match.
  writeStub(
    join(binDir, 'security'),
    `#!/bin/sh
if [ "$1" = "find-certificate" ]; then exit 44; fi
if [ "$1" = "dump-trust-settings" ]; then
  echo "Cert 0: SeuOffice Migration Runner CA"
  cat "${filler}"
  exit 0
fi
exit 1
`,
  )
  const trust = runStrict(harness, { env })
  assert.equal(trust.status, 0, trust.stderr + trust.stdout)
  assert.match(trust.stdout, /^PRESENT$/m)

  // The lowercase SHA-1 heads a megabyte of certificate listing without the CA name.
  writeStub(
    join(binDir, 'security'),
    `#!/bin/sh
if [ "$1" = "find-certificate" ]; then
  echo "SHA-1 hash: deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"
  cat "${filler}"
  exit 0
fi
if [ "$1" = "dump-trust-settings" ]; then
  echo "SecTrustSettingsCopyCertificates: No Trust Settings were found." >&2
  exit 1
fi
exit 1
`,
  )
  const cert = runStrict(harness, { env })
  assert.equal(cert.status, 0, cert.stderr + cert.stdout)
  assert.match(cert.stdout, /^PRESENT$/m)
})

test('P1-b: a timed-out privileged CA cleanup leaves no process of its tree running', (t) => {
  if (process.platform === 'win32') return
  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnCaPresent = extractFunction(macRunner, 'proxy_ca_present')
  const fnCleanupTls = extractFunction(macRunner, 'cleanup_proxy_tls')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-ca-tree-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  const caFile = join(root, 'ca.pem')
  const securityPid = join(root, 'security.pid')
  const grandchildPid = join(root, 'grandchild.pid')
  mkdirSync(binDir)
  writeFileSync(caFile, 'dummy-ca\n')
  writeStub(join(binDir, 'sudo'), sudoPassthroughStub)
  writeStub(
    join(binDir, 'security'),
    `#!/bin/sh
if [ "$1" = "delete-certificate" ]; then
  echo $$ > "${securityPid}"
  sleep 60 &
  echo $! > "${grandchildPid}"
  wait
fi
exit 0
`,
  )
  const res = runStrict(
    `
proxy_ca="${caFile}"
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1="DEADBEEFDEADBEEFDEADBEEFDEADBEEFDEADBEEF"
proxy_ca_installed=true
cleanup_failed=
CLEANUP_PROXY_TLS_TIMEOUT=4
result() { printf '%s\\n' "$1"; }
${boundedGroupSh}
${fnTimeout}
${fnCaPresent}
${fnCleanupTls}
if cleanup_proxy_tls; then echo UNEXPECTED_PASS; exit 0; fi
exit 9
`,
    { env: { PATH: `${binDir}:${process.env.PATH ?? ''}` } },
  )
  assert.equal(res.status, 9, res.stderr + res.stdout)
  assert.match(res.stdout, /FAILED: temporary proxy CA cleanup failed/)
  const pids = [securityPid, grandchildPid].map((f) => Number(readFileSync(f, 'utf8').trim()))
  for (const pid of pids) {
    const dead = waitDead(pid)
    if (!dead) process.kill(pid, 'SIGKILL')
    assert.ok(dead, `process ${pid} of the privileged cleanup tree survived its timeout`)
  }
})

test('P1-b: run_with_timeout sweeps processes a finished command left behind', (t) => {
  if (process.platform === 'win32') return
  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-sweep-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const pidFile = join(root, 'straggler.pid')
  const res = runStrict(`
${fnTimeout}
rc=0
run_with_timeout 10 /bin/sh -c 'sleep 60 >/dev/null 2>&1 & echo $! > "${pidFile}"; exit 0' || rc=$?
echo "RC=$rc"
`)
  assert.equal(res.status, 0, res.stderr + res.stdout)
  assert.match(res.stdout, /RC=0/)
  const pid = Number(readFileSync(pidFile, 'utf8').trim())
  const dead = waitDead(pid)
  if (!dead) process.kill(pid, 'SIGKILL')
  assert.ok(dead, 'a process left by the bounded command must not outlive it')
})

test('P1-c: UI driver, profile verify and openssl calls have deadlines and a missed one is recorded as a failure', (t) => {
  if (process.platform === 'win32') return
  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnBounded = extractFunction(macRunner, 'run_bounded')
  const fnCheck = extractFunction(macRunner, 'mac_ui_check')
  const fnUpdate = extractFunction(macRunner, 'mac_ui_update')
  const fnEnsureDir = extractFunction(macRunner, 'ensure_secrets_dir')
  const fnKeychain = extractFunction(macRunner, 'ensure_g6_keychain_pw')
  const fnMakeSecret = extractFunction(macRunner, 'make_g6_secret')
  const fnSetupTls = extractFunction(macRunner, 'setup_proxy_tls')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-deadline-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  const secretsDir = join(root, 'secrets')
  mkdirSync(binDir)
  const hang = `#!/bin/sh
sleep 60
`
  const uiStub = join(root, 'mac-ui')
  writeStub(uiStub, hang)
  writeStub(join(binDir, 'openssl'), hang)
  writeStub(join(binDir, 'security'), '#!/bin/sh\nexit 0\n')
  const env = {
    PATH: `${binDir}:${process.env.PATH ?? ''}`,
    MAC_UI_CHECK_TIMEOUT: '1',
    MAC_UI_UPDATE_TIMEOUT: '1',
    OPENSSL_TIMEOUT: '1',
  }
  const prelude = `
result() { printf '%s\\n' "$1"; }
build_mac_ui_driver() { return 0; }
mac_ui_bin="${uiStub}"
app_pid=12345
here="${root}"
ud="${root}"
to_receipt=
unmodified_mode=false
keychain_pw_file="${join(secretsDir, 'g6-keychain.pw')}"
secrets_dir="${secretsDir}"
proxy_ca=
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1=
proxy_cert=
proxy_key=
proxy_ca_installed=false
timeout_failed=
${boundedGroupSh}
${fnTimeout}
${fnBounded}
${fnCheck}
${fnUpdate}
${fnEnsureDir}
${fnMakeSecret}
${fnKeychain}
${fnSetupTls}
`
  for (const call of [
    'mac_ui_check "doc.docx" "0.13.0" ""',
    'mac_ui_update "0.13.0" "0.13.1"',
    'ensure_g6_keychain_pw',
    'setup_proxy_tls',
  ]) {
    const startedAt = Date.now()
    const res = runStrict(
      `${prelude}
if ${call}; then echo UNEXPECTED_PASS; exit 0; fi
echo "RECORDED=$timeout_failed"
exit 7
`,
      { env },
    )
    const elapsedMs = Date.now() - startedAt
    assert.equal(res.status, 7, `${call}: ${res.stderr}${res.stdout}`)
    assert.ok(elapsedMs < 10000, `${call} ignored its deadline (${elapsedMs}ms)`)
    assert.match(res.stdout, /FAILED: .*timed out after 1s/, call)
    assert.match(res.stdout, /RECORDED=.+/, call)
  }
  assert.throws(
    () => readFileSync(join(secretsDir, 'g6-keychain.pw')),
    'a timed-out password generation must not leave a partial password file',
  )

  // A recorded deadline miss blocks the passing receipt.
  const gate = macRunner.slice(
    macRunner.indexOf('result "second update checked $next_version"'),
    macRunner.indexOf('run_passed=true'),
  )
  assert.match(gate, /timeout_failed/)
})

test('P1-d: secret, work and WebView store removal verifies absence and fails closed', (t) => {
  if (process.platform === 'win32') return
  const fnRemove = extractFunction(macRunner, 'remove_paths_verified')
  const fnCleanupSecrets = extractFunction(macRunner, 'cleanup_secrets')
  const fnCleanupWork = extractFunction(macRunner, 'cleanup_work')
  const fnInstallFrom = extractFunction(macRunner, 'install_from')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-rm-'))
  const locked = []
  t.after(() => {
    for (const dir of locked) chmodSync(dir, 0o700)
    rmSync(root, { recursive: true, force: true })
  })
  const lockedDir = (dir) => {
    mkdirSync(join(dir, 'locked'), { recursive: true })
    writeFileSync(join(dir, 'locked', 'secret'), 'x')
    chmodSync(join(dir, 'locked'), 0o500)
    locked.push(join(dir, 'locked'))
    return dir
  }
  const secretsDir = lockedDir(join(root, 'secrets'))
  const workDir = lockedDir(join(root, 'work'))
  const webkit = lockedDir(join(root, 'WebKit', 'com.seuput.seuoffice'))
  const binDir = join(root, 'bin')
  const dittoMarker = join(root, 'ditto-called')
  mkdirSync(binDir)
  writeStub(join(binDir, 'ditto'), `#!/bin/sh\necho called > "${dittoMarker}"\n`)
  const res = runStrict(
    `
result() { printf '%s\\n' "$1"; }
clear_adhoc_keychain_items() { return 0; }
cleanup_failed=
secrets_dir="${secretsDir}"
work_dir="${workDir}"
app="${join(root, 'Applications', 'SeuOffice.app')}"
default_webkit="${webkit}"
from_zip="${join(root, 'from.zip')}"
unmodified_mode=true
${fnRemove}
${fnCleanupSecrets}
${fnCleanupWork}
${fnInstallFrom}
if cleanup_secrets; then echo SECRETS_PASS; fi
if cleanup_work; then echo WORK_PASS; fi
if (install_from); then echo INSTALL_PASS; fi
echo "REASON=$cleanup_failed"
`,
    { env: { PATH: `${binDir}:${process.env.PATH ?? ''}` } },
  )
  assert.equal(res.status, 0, res.stderr + res.stdout)
  assert.doesNotMatch(res.stdout, /SECRETS_PASS|WORK_PASS|INSTALL_PASS/)
  assert.match(res.stdout, /REASON=.*secret/)
  assert.match(res.stdout, /REASON=.*work/)
  assert.match(res.stdout, /FAILED: .*WebView store/)
  assert.throws(
    () => readFileSync(dittoMarker),
    'install must not proceed over a residual WebView store',
  )
})

test('P1-e: a run invalidates an earlier passing receipt before anything can fail, and a failing exit removes it', (t) => {
  if (process.platform === 'win32') return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-receipt-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const out = join(root, 'out')
  const home = join(root, 'home')
  const runnerTemp = join(root, 'runner-temp')
  mkdirSync(out)
  mkdirSync(home)
  mkdirSync(runnerTemp)
  const stale = [
    'result.json',
    'result.txt',
    'to-yml-evidence.json',
    'next-yml-evidence.json',
    'to-receipt.json',
    'next-receipt.json',
  ]
  const seedStale = () => {
    for (const name of stale) writeFileSync(join(out, name), '{"passed":true}\n')
  }

  // 1. Not a GitHub-hosted runner: the host guard stops the run before it deletes
  // or creates anything, so a developer machine keeps every file as it was.
  seedStale()
  const fresh = join(root, 'never-created')
  for (const target of [out, fresh]) {
    const guard = spawnSync('/bin/bash', [macRunnerPath, 'v0', 'to.zip', '0.0.1', target, '', ''], {
      encoding: 'utf8',
      env: { ...process.env, GITHUB_ACTIONS: '', RUNNER_ENVIRONMENT: '', RUNNER_TEMP: '' },
    })
    assert.notEqual(guard.status, 0)
    assert.match(guard.stderr, /GitHub-hosted runner/)
  }
  for (const name of stale) {
    assert.equal(
      readFileSync(join(out, name), 'utf8'),
      '{"passed":true}\n',
      `${name} must not be touched off a GitHub-hosted runner`,
    )
  }
  assert.throws(() => readFileSync(fresh), 'the output folder must not be created off a runner')

  // 2. A run that fails later (the default profile cannot be proven absent) leaves no receipt either.
  seedStale()
  const blocked = spawnSync('/bin/bash', [macRunnerPath, 'v0', 'to.zip', '0.0.1', out, '', ''], {
    encoding: 'utf8',
    timeout: 20000,
    env: {
      ...process.env,
      HOME: home,
      GITHUB_ACTIONS: 'true',
      RUNNER_ENVIRONMENT: 'github-hosted',
      RUNNER_TEMP: runnerTemp,
    },
  })
  assert.notEqual(blocked.status, 0, blocked.stderr + blocked.stdout)
  assert.throws(() => readFileSync(join(out, 'result.json')))
  assert.doesNotMatch(readFileSync(join(out, 'result.txt'), 'utf8'), /passed/)

  // 3. The exit handler drops a receipt whenever the run's final status is a failure.
  const fnFinish = extractFunction(macRunner, 'finish_exit')
  const fnPathAbsent = extractFunction(macRunner, 'path_absent')
  for (const [rc, cleanup, expected] of [
    ['3', '', 3],
    ['0', 'secret files cleanup failed', 1],
  ]) {
    writeFileSync(join(out, 'result.json'), '{"passed":true}\n')
    const res = runStrict(
      `
out="${out}"
run_passed=true
cleanup_failed="${cleanup}"
timeout_failed=
${fnPathAbsent}
${fnFinish}
finish_exit ${rc}
`,
    )
    assert.equal(res.status, expected, res.stderr + res.stdout)
    assert.throws(() => readFileSync(join(out, 'result.json')), `receipt kept after exit ${rc}`)
  }
})

test('P1-f: a surviving process group is a failure (125) even when the command exited with an absence code', () => {
  if (process.platform === 'win32') return
  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  // Mock a process group that outlives every kill: the group never reads as gone.
  const survivor = fnTimeout.replace(
    'const groupGone = () => {',
    'const groupGone = () => false\n    const realGroupGone = () => {',
  )
  assert.notEqual(survivor, fnTimeout, 'groupGone not found in run_with_timeout')
  const res = runStrict(`
${survivor}
rc=0
run_with_timeout 10 /bin/sh -c 'exit 44' 2>/dev/null || rc=$?
echo "RC=$rc"
`)
  assert.equal(res.status, 0, res.stderr + res.stdout)
  assert.match(
    res.stdout,
    /^RC=125$/m,
    'exit 44 means "not found" to callers; a surviving group must not read as that',
  )
})

test('P1-g: an absence that cannot be checked (permission denied) is not an absence', (t) => {
  if (process.platform === 'win32' || process.getuid?.() === 0) return
  const fnPathAbsent = extractFunction(macRunner, 'path_absent')
  const fnRemove = extractFunction(macRunner, 'remove_paths_verified')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-absent-'))
  const sealed = join(root, 'sealed')
  t.after(() => {
    chmodSync(sealed, 0o700)
    rmSync(root, { recursive: true, force: true })
  })
  mkdirSync(join(sealed, 'store'), { recursive: true })
  writeFileSync(join(sealed, 'store', 'residue'), 'x')
  chmodSync(sealed, 0o000)
  const res = runStrict(`
result() { printf '%s\\n' "$1"; }
cleanup_failed=
${fnPathAbsent}
${fnRemove}
for p in "${join(root, 'missing')}" "${join(root)}" "${join(sealed, 'store')}"; do
  rc=0; path_absent "$p" || rc=$?; echo "ABSENT_RC=$rc"
done
if remove_paths_verified "sealed store" "${join(sealed, 'store')}"; then echo REMOVE_PASS; fi
echo "REASON=$cleanup_failed"
`)
  assert.equal(res.status, 0, res.stderr + res.stdout)
  assert.deepEqual(
    [...res.stdout.matchAll(/ABSENT_RC=(\d+)/g)].map((m) => m[1]),
    ['0', '1', '2'],
    'missing, present and unreadable paths',
  )
  assert.doesNotMatch(res.stdout, /REMOVE_PASS/)
  assert.match(res.stdout, /REASON=.*sealed store/)
})

test('P1-h: the passing receipt is written only after every store is proven absent and every cleanup and write succeeded', (t) => {
  if (process.platform === 'win32' || process.getuid?.() === 0) return
  const fnPathAbsent = extractFunction(macRunner, 'path_absent')
  const fnRemove = extractFunction(macRunner, 'remove_paths_verified')
  const fnReceipt = extractFunction(macRunner, 'write_receipt')
  const fnFinish = extractFunction(macRunner, 'finish_exit')
  const unlock = []
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-pass-'))
  t.after(() => {
    for (const dir of unlock) chmodSync(dir, 0o700)
    rmSync(root, { recursive: true, force: true })
  })
  const run = (name, { rc = 0, passed = true, cleanup = '', setup = () => {} } = {}) => {
    const dir = join(root, name)
    const out = join(dir, 'out')
    const ud = join(dir, 'Application Support', 'seuoffice')
    const webkit = join(dir, 'WebKit', 'com.seuput.seuoffice')
    for (const store of [ud, webkit]) {
      mkdirSync(join(store, 'Default'), { recursive: true })
      writeFileSync(join(store, 'Default', 'data'), 'x')
    }
    mkdirSync(out, { recursive: true })
    writeFileSync(join(out, 'notes.tsv'), '')
    writeFileSync(join(out, 'result.txt'), '')
    setup({ out, ud, webkit })
    const res = runStrict(`
out="${out}"
default_ud="${ud}"
default_webkit="${webkit}"
from=v0.12.40 to_version=0.13.0 next_version=0.13.1 channel=latest
to_receipt= next_receipt=
adhoc_keychain_cleared=true feed_rewritten=false resigned=false
run_passed=${passed}
cleanup_failed="${cleanup}"
timeout_failed=
quit_failed=
result() { printf '%s\\n' "$1" >>"$out/result.txt"; }
${fnPathAbsent}
${fnRemove}
${fnReceipt}
${fnFinish}
finish_exit ${rc}
`)
    let receipt = null
    try {
      receipt = JSON.parse(readFileSync(join(out, 'result.json'), 'utf8'))
    } catch {}
    return { res, receipt, out, ud, webkit }
  }

  // Everything clean: the stores are removed and proven gone, then the receipt is written.
  const ok = run('ok')
  assert.equal(ok.res.status, 0, ok.res.stderr + ok.res.stdout)
  assert.equal(ok.receipt?.passed, true)
  assert.throws(() => readFileSync(join(ok.webkit, 'Default', 'data')), 'WebKit store left behind')
  assert.throws(() => readFileSync(join(ok.ud, 'Default', 'data')), 'profile left behind')
  assert.match(readFileSync(join(ok.out, 'result.txt'), 'utf8'), /^passed$/m)

  const failing = {
    // the last WebKit store cannot be removed
    'webkit-residue': {
      setup: ({ webkit }) => {
        chmodSync(join(webkit, 'Default'), 0o500)
        unlock.push(join(webkit, 'Default'))
      },
    },
    // the WebKit store cannot even be checked
    'webkit-unreadable': {
      setup: ({ webkit }) => {
        const parent = join(webkit, '..')
        chmodSync(parent, 0o000)
        unlock.push(parent)
      },
    },
    // a cleanup step of the exit handler failed
    'cleanup-failed': { cleanup: 'synthetic keychain item still present or deletion failed' },
    // the output folder refuses the receipt
    'out-read-only': {
      setup: ({ out }) => {
        chmodSync(out, 0o500)
        unlock.push(out)
      },
    },
    // the run never reached its end
    'not-passed': { passed: false },
  }
  for (const [name, opts] of Object.entries(failing)) {
    const r = run(name, opts)
    assert.notEqual(r.res.status, 0, `${name}: ${r.res.stderr}${r.res.stdout}`)
    assert.equal(r.receipt, null, `${name}: a passing receipt was left behind`)
    assert.throws(
      () => readFileSync(join(r.out, 'result.json.tmp')),
      `${name}: partial receipt left`,
    )
    assert.doesNotMatch(readFileSync(join(r.out, 'result.txt'), 'utf8'), /^passed$/m, name)
  }
})

test('P1-h: a cleanup failure in the exit trap leaves no passing receipt', (t) => {
  if (process.platform === 'win32') return
  const names = [
    'path_absent',
    'remove_paths_verified',
    'cleanup_secrets',
    'cleanup_work',
    'stop_feed_server',
    'force_stop',
    'write_receipt',
    'finish_exit',
  ]
  const fns = names.map((name) => extractFunction(macRunner, name)).join('\n')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-trap-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const out = join(root, 'out')
  mkdirSync(out)
  writeFileSync(join(out, 'notes.tsv'), '')
  const res = runStrict(`
app="/nonexistent/SeuOffice.app"
out="${out}"
secrets_dir="${join(root, 'secrets')}"
work_dir="${join(root, 'work')}"
default_ud="${join(root, 'ud')}"
default_webkit="${join(root, 'webkit')}"
from=v0 to_version=0.13.0 next_version= channel=latest to_receipt= next_receipt=
adhoc_keychain_cleared=true feed_rewritten=false resigned=false
cleanup_failed= timeout_failed= quit_failed=
result() { printf '%s\\n' "$1" >>"$out/result.txt"; }
clear_adhoc_keychain_items() { cleanup_failed="synthetic keychain item still present"; return 1; }
cleanup_proxy_tls() { return 0; }
${fns}
${macRunner.match(/^trap '.*' EXIT$/m)[0]}
run_passed=true
exit 0
`)
  assert.equal(res.status, 1, res.stderr + res.stdout)
  assert.throws(
    () => readFileSync(join(out, 'result.json')),
    'receipt written despite a failed cleanup',
  )
})

test('P1-i: a trust listing cut by a deadline or a surviving process is not proof of absence', () => {
  if (process.platform === 'win32') return
  const fnCaPresent = extractFunction(macRunner, 'proxy_ca_present')
  for (const rc of [124, 125]) {
    const res = runStrict(`
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1="DEADBEEFDEADBEEFDEADBEEFDEADBEEFDEADBEEF"
run_with_timeout() {
  shift
  if [ "$1 $2" = "security find-certificate" ]; then return 44; fi
  echo "SecTrustSettingsCopyCertificates: No Trust Settings were found."
  return ${rc}
}
${fnCaPresent}
if proxy_ca_present; then echo PRESENT; else echo ABSENT; fi
`)
    assert.equal(res.status, 0, res.stderr + res.stdout)
    assert.match(res.stdout, /^PRESENT$/m, `trust listing ended with ${rc}`)
  }
})

test('P1-i: force_stop proves no app process outlives the run', (t) => {
  if (process.platform === 'win32') return
  const fnForceStop = extractFunction(macRunner, 'force_stop')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-force-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  mkdirSync(binDir)
  writeStub(join(binDir, 'pkill'), '#!/bin/sh\nexit 0\n')
  // 0: a process that survives every kill; 3: pgrep itself failed
  for (const pgrepRc of [0, 3]) {
    writeStub(join(binDir, 'pgrep'), `#!/bin/sh\nexit ${pgrepRc}\n`)
    const res = runStrict(
      `
app="/nonexistent/SeuOffice.app"
cleanup_failed=
result() { printf '%s\\n' "$1"; }
ask_quit() { :; }
wait_until() { return 1; }
clear_adhoc_keychain_items() { return 0; }
${fnForceStop}
force_stop || true
echo "REASON=$cleanup_failed"
`,
      { env: { PATH: `${binDir}:${process.env.PATH ?? ''}` } },
    )
    assert.equal(res.status, 0, res.stderr + res.stdout)
    assert.match(res.stdout, /REASON=.*SeuOffice process/, `pgrep exit ${pgrepRc}`)
  }
})

// Extracts the receipt helpers a passing exit needs, with the real result().
function receiptHarness() {
  return [
    'path_absent',
    'remove_paths_verified',
    'append_line',
    'result',
    'write_receipt',
    'finish_exit',
  ]
    .map((name) => extractFunction(macRunner, name))
    .join('\n')
}

function receiptOut(root, name) {
  const dir = join(root, name)
  const out = join(dir, 'out')
  mkdirSync(out, { recursive: true })
  writeFileSync(join(out, 'notes.tsv'), '')
  writeFileSync(join(out, 'result.txt'), '')
  return {
    out,
    prelude: `
out="${out}"
default_ud="${join(dir, 'ud')}"
default_webkit="${join(dir, 'webkit')}"
from=v0.12.40 to_version=0.13.0 next_version= channel=latest
to_receipt= next_receipt=
adhoc_keychain_cleared=true feed_rewritten=false resigned=false
run_passed=true cleanup_failed= timeout_failed= quit_failed= write_failed=
`,
  }
}

test('P1-j: a refused write of the summary or an evidence file blocks the passing receipt', (t) => {
  if (process.platform === 'win32' || process.getuid?.() === 0) return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-write-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const fns = receiptHarness()

  // result() itself reports the refused write and records it.
  {
    const { out, prelude } = receiptOut(root, 'result-rc')
    chmodSync(join(out, 'result.txt'), 0o400)
    const res = runStrict(`${prelude}
${fns}
rc=0
result "a line" || rc=$?
echo "RC=$rc"
echo "WRITE=$write_failed"
`)
    assert.equal(res.status, 0, res.stderr + res.stdout)
    assert.doesNotMatch(res.stdout, /^RC=0$/m, 'a refused summary write must not read as success')
    assert.match(res.stdout, /^WRITE=.*result\.txt/m)
  }

  // the summary is read-only at the exit: no receipt, a failing exit
  {
    const { out, prelude } = receiptOut(root, 'read-only-summary')
    chmodSync(join(out, 'result.txt'), 0o400)
    const res = runStrict(`${prelude}
${fns}
finish_exit 0
`)
    assert.notEqual(res.status, 0, res.stderr + res.stdout)
    assert.throws(
      () => readFileSync(join(out, 'result.json')),
      'receipt written beside a refused summary',
    )
  }

  // a line lost earlier, where the caller ignored the status, still blocks the receipt
  {
    const { out, prelude } = receiptOut(root, 'lost-line')
    const res = runStrict(`${prelude}
${fns}
chmod 400 "$out/result.txt"
if ! result "[clean] checked 0.13.0"; then :; fi
chmod 600 "$out/result.txt"
finish_exit 0
`)
    assert.notEqual(res.status, 0, res.stderr + res.stdout)
    assert.throws(() => readFileSync(join(out, 'result.json')), 'receipt written after a lost line')
  }

  // a quit note that cannot be recorded (notes.tsv feeds the receipt) blocks it too
  {
    const { out, prelude } = receiptOut(root, 'lost-note')
    const fnSettle = extractFunction(macRunner, 'settle_quit')
    const res = runStrict(`${prelude}
here="${import.meta.dirname}"
first_window=1
calls=0
ask_quit() { :; }
diagnose() { :; }
# the first request does not end the app (0.12.43), the second does
wait_until() { calls=$((calls + 1)); [ "$calls" -ge 2 ]; }
${fns}
${fnSettle}
chmod 400 "$out/notes.tsv"
settle_quit stop 0.12.43 ask || true
chmod 600 "$out/notes.tsv"
finish_exit 0
`)
    assert.notEqual(res.status, 0, res.stderr + res.stdout)
    assert.throws(() => readFileSync(join(out, 'result.json')), 'receipt written after a lost note')
  }
})

test('P1-k: a quit request whose osascript group survives or misses its deadline is a failure, never success', (t) => {
  if (process.platform === 'win32') return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-askquit-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const fns = [receiptHarness(), extractFunction(macRunner, 'run_bounded')].join('\n')
  const fnAsk = extractFunction(macRunner, 'ask_quit')
  const fnSettle = extractFunction(macRunner, 'settle_quit')
  for (const [rc, fails] of [
    [125, true],
    [124, true],
    // osascript's own error (the app already gone): settle_quit judges by the process
    [1, false],
    [0, false],
  ]) {
    const { out, prelude } = receiptOut(root, `rc-${rc}`)
    const res = runStrict(`${prelude}
bundle_id=com.seuput.seuoffice
here="${import.meta.dirname}"
first_window=1
run_with_timeout() { shift; [ "$1" = osascript ] || return 99; return ${rc}; }
diagnose() { :; }
wait_until() { return 0; }
${fns}
${fnAsk}
${fnSettle}
arc=0
ask_quit || arc=$?
echo "ASK=$arc"
src=0
settle_quit stop 0.12.44 ask || src=$?
echo "SETTLE=$src"
finish_exit 0
`)
    const receipt = (() => {
      try {
        return readFileSync(join(out, 'result.json'), 'utf8')
      } catch {
        return null
      }
    })()
    if (fails) {
      assert.match(res.stdout, new RegExp(`^ASK=${rc}$`, 'm'), res.stderr + res.stdout)
      assert.match(res.stdout, new RegExp(`^SETTLE=${rc}$`, 'm'), res.stderr + res.stdout)
      assert.notEqual(res.status, 0, `osascript ${rc}: ${res.stderr}${res.stdout}`)
      assert.equal(receipt, null, `osascript ${rc}: a passing receipt was issued`)
    } else {
      assert.match(res.stdout, /^ASK=0$/m, res.stderr + res.stdout)
      assert.equal(res.status, 0, `osascript ${rc}: ${res.stderr}${res.stdout}`)
      assert.notEqual(receipt, null, `osascript ${rc}: no receipt`)
    }
  }
})

test('P1-k: an unverifiable process listing never reads as a quit app', (t) => {
  if (process.platform === 'win32') return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-pgrep-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  mkdirSync(binDir)
  writeStub(join(binDir, 'pgrep'), '#!/bin/sh\nexit "${PGREP_RC:-3}"\n')
  const fnDone = extractFunction(macRunner, 'quit_done')
  const fnStop = extractFunction(macRunner, 'stop_app')
  for (const pgrepRc of [2, 3]) {
    const res = runStrict(
      `
app="/nonexistent/SeuOffice.app"
quit_target=
quit_failed=
result() { printf '%s\\n' "$1"; }
version() { echo 0.13.0; }
settle_quit() { echo SETTLE_CALLED; }
${fnDone}
${fnStop}
if quit_done; then echo DONE; else echo NOT_DONE; fi
src=0
stop_app probe || src=$?
echo "STOP=$src"
`,
      { env: { PATH: `${binDir}:${process.env.PATH ?? ''}`, PGREP_RC: String(pgrepRc) } },
    )
    assert.equal(res.status, 0, res.stderr + res.stdout)
    assert.match(res.stdout, /^NOT_DONE$/m, `pgrep exit ${pgrepRc} read as a quit app`)
    assert.doesNotMatch(res.stdout, /^STOP=0$/m, `stop_app passed on pgrep exit ${pgrepRc}`)
  }
})

test('P1-k: the unsaved-changes checks fail closed on unreadable logs, cut listings and surviving osascript groups', (t) => {
  if (process.platform === 'win32' || process.getuid?.() === 0) return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-unsaved-'))
  const ud = join(root, 'ud')
  mkdirSync(ud)
  t.after(() => {
    chmodSync(join(ud, 'update-log.txt'), 0o600)
    rmSync(root, { recursive: true, force: true })
  })
  const log = join(ud, 'update-log.txt')
  const fnInstall = extractFunction(macRunner, 'no_install_began')
  const fnAbsent = extractFunction(macRunner, 'path_absent')
  const check = () =>
    runStrict(`
ud="${ud}"
update_log_mark=0
${fnAbsent}
${fnInstall}
if no_install_began; then echo NO_INSTALL; else echo INSTALL; fi
`)
  // the install began, and a long log follows the line (grep -q stops early)
  writeFileSync(log, 'phase will-quit\n' + 'phase download progress 50%\n'.repeat(200000))
  let res = check()
  assert.equal(res.status, 0, res.stderr + res.stdout)
  assert.match(res.stdout, /^INSTALL$/m, 'an install that began must be seen in a long log')
  // a log that exists but cannot be read proves nothing
  writeFileSync(log, 'phase checking\n')
  chmodSync(log, 0o000)
  res = check()
  assert.match(res.stdout, /^INSTALL$/m, 'an unreadable log must not read as no install')
  chmodSync(log, 0o600)
  // no log yet: nothing began
  rmSync(log)
  res = check()
  assert.match(res.stdout, /^NO_INSTALL$/m, res.stderr + res.stdout)
  writeFileSync(log, '')

  // the sheet query printed "no-sheet" but its group survived: not a closed sheet
  const out = join(root, 'out')
  mkdirSync(out)
  const fns = ['run_bounded', 'ui_buttons', 'ui_click', 'prompt_gone']
    .map((name) => extractFunction(macRunner, name))
    .join('\n')
  res = runStrict(`
out="${out}"
timeout_failed=
result() { printf '%s\\n' "$1"; }
run_with_timeout() { cat >/dev/null; echo no-sheet; return 125; }
${fns}
if prompt_gone; then echo GONE; else echo NOT_GONE; fi
echo "T1=$timeout_failed"
timeout_failed=
run_with_timeout() { cat >/dev/null; echo "clicked Cancel"; return 125; }
crc=0
ui_click Cancel >"$out/ui-click.txt" 2>&1 || crc=$?
echo "CLICK=$crc"
echo "T2=$timeout_failed"
`)
  assert.equal(res.status, 0, res.stderr + res.stdout)
  assert.match(res.stdout, /^NOT_GONE$/m, 'a surviving sheet query must not read as a closed sheet')
  assert.match(res.stdout, /^T1=.+left processes running/m)
  assert.match(res.stdout, /^CLICK=125$/m)
  assert.match(res.stdout, /^T2=.+left processes running/m)
})

test('the old app relaunch answers the launch list the seeded recovery copy raises before waiting for the document, and fails closed when it cannot', (t) => {
  if (process.platform === 'win32') return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-launch-list-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const fnUpdatePath = extractFunction(macRunner, 'update_path')
  const fnOriginUpdate = extractFunction(macRunner, 'origin_update')
  const run = (launchList) => {
    const out = join(root, launchList.name)
    mkdirSync(out, { recursive: true })
    return runStrict(`
out="${out}"
here=/nonexistent
port=9229
default_ud=/nonexistent/ud
to_receipt=/nonexistent/to-receipt.json
unmodified_mode=true
channel=latest
to_version=0.13.0
keychain_pw_file=/dev/null
work_dir=/nonexistent/work
result() { printf 'RESULT %s\\n' "$1"; }
diagnose() { echo "DIAG $1"; }
install_from() { :; }
version() { echo 0.12.61; }
stop_app() { :; }
ensure_g6_keychain_pw() { :; }
sleep() { :; }
start_app() { echo START; }
wait_docs_page() { echo WAIT_DOCS; }
probe() { [ "$1" = update ] && { echo PROBE_UPDATE; exit 0; }; :; }
run_bounded() { shift 2; "$@"; }
node() {
  case "$2" in
    launch-list) echo LAUNCH_LIST >&2; ${launchList.body} ;;
    *) : ;;
  esac
}
origin_shell() { echo electron; }
${fnOriginUpdate}
${fnUpdatePath}
update_path clean "$default_ud"
`)
  }

  const answered = run({ name: 'answered', body: `echo '{"list":"answered"}'` })
  assert.equal(answered.status, 0, answered.stderr + answered.stdout)
  assert.match(answered.stdout, /RESULT \[clean\] old app launch list: \{"list":"answered"\}/)
  const lines = answered.stdout.split('\n')
  const secondStart = lines.lastIndexOf('START')
  assert.ok(secondStart > lines.indexOf('RESULT [clean] seeded'), answered.stdout)
  assert.ok(lines.indexOf('WAIT_DOCS') > secondStart, answered.stdout)
  assert.match(answered.stdout, /PROBE_UPDATE/)

  for (const body of ['return 1', 'return 124']) {
    const failed = run({ name: `failed-${body.replace(' ', '-')}`, body })
    assert.notEqual(failed.status, 0, `${body}: ${failed.stdout}`)
    assert.match(failed.stdout, /DIAG clean-launch-list/)
    assert.match(
      failed.stdout,
      /RESULT FAILED: \[clean\] the old app's crash-recovery launch list was not answered/,
    )
    assert.doesNotMatch(failed.stdout, /WAIT_DOCS|PROBE_UPDATE/)
  }
})

// A Tauri origin release (0.13.0 on) has no DevTools port: G6 run 47124128247
// failed every v0.13.0 job at the first CDP probe. It is driven through its own
// UI and seeded while it is not running.
test('origin_shell tells an Electron release from a Tauri one by the bundle', (t) => {
  if (process.platform === 'win32') return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-origin-shell-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const app = join(root, 'SeuOffice.app')
  mkdirSync(join(app, 'Contents', 'MacOS'), { recursive: true })
  const fn = extractFunction(macRunner, 'origin_shell')
  const shell = () => runStrict(`app="${app}"\n${fn}\norigin_shell`).stdout.trim()
  assert.equal(shell(), 'tauri')
  mkdirSync(join(app, 'Contents', 'Frameworks', 'Electron Framework.framework'), {
    recursive: true,
  })
  assert.equal(shell(), 'electron')
})

test('a Tauri origin opens the document through its UI, is seeded while stopped and updates through its update card, never through CDP', (t) => {
  if (process.platform === 'win32') return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-tauri-origin-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const fns = ['update_path', 'origin_update', 'recent_has', 'wait_until', 'session_drops']
    .map((name) => extractFunction(macRunner, name))
    .join('\n')
  const run = (
    name,
    { openFails = false, mode = 'clean', sessionKept = false, releaseFails = false } = {},
  ) => {
    const out = join(root, name)
    mkdirSync(out, { recursive: true })
    return runStrict(`
out="${out}"
here=/nonexistent
default_ud="${join(root, name, 'ud')}"
to_receipt=/nonexistent/to-receipt.json
unmodified_mode=true
channel=latest
to_version=0.13.1
keychain_pw_file=/dev/null
work_dir=/nonexistent/work
app=/Applications/SeuOffice.app
open_fails=${openFails ? 1 : ''}
session_kept=${sessionKept ? 1 : ''}
release_fails=${releaseFails ? 1 : ''}
result() { printf 'RESULT %s\\n' "$1"; }
diagnose() { echo "DIAG $1"; }
install_from() { :; }
version() { echo 0.13.0; }
origin_shell() { echo tauri; }
stop_app() { echo "STOP $1"; }
ensure_g6_keychain_pw() { echo KEYCHAIN; }
sleep() { :; }
start_app() { echo CDP_START; }
start_candidate_app() { echo "START\${1:+ $(basename "$1")}"; }
mac_ui_open() {
  echo OPEN
  [ -z "$open_fails" ] || return 1
  mkdir -p "$ud"
  printf '["%s"]' "$out/migration-test-${mode}.docx" >"$ud/recent.json"
}
mac_ui_close_tabs() { echo CLOSE_TABS; }
mac_ui_offer() { echo "OFFER $1 $2"; }
open() { echo "OPEN_FILE $2 $(basename "$3")"; }
mac_ui_update() { echo "UI_UPDATE $1 $2"; exit 0; }
unsaved_prompt() { echo "UNSAVED $3"; exit 0; }
probe() { echo "PROBE $1"; }
run_bounded() { shift 2; "$@"; }
# the seeding runs with stdout to /dev/null: its calls are recorded on fd 3
exec 3>&1
node() {
  echo "NODE $2 \${*:3}" >&3
  case "$2" in
    # the record still lists the document, or the origin never applied the marker
    session-drops) [ -z "$session_kept" ] || { echo 'the session record lists it' >&2; return 1; } ;;
    release-native-ls) [ -z "$release_fails" ] ;;
  esac
}
${fns}
update_path ${mode} "$default_ud"
`)
  }

  const ok = run('clean')
  assert.equal(ok.status, 0, ok.stderr + ok.stdout)
  assert.match(ok.stdout, /RESULT \[clean\] installed 0\.13\.0 \(latest, tauri\)/)
  assert.doesNotMatch(ok.stdout, /CDP_START|PROBE|seed-ls|launch-list/)
  const lines = ok.stdout.split('\n')
  const at = (pattern, from = 0) => {
    const index = lines.findIndex((line, i) => i >= from && pattern.test(line))
    assert.notEqual(index, -1, `${pattern} after line ${from}: ${ok.stdout}`)
    return index
  }
  const firstOpen = at(/^OPEN$/, at(/^START migration-test-clean\.docx$/, at(/^KEYCHAIN$/)))
  // the document's tab closed before it stops: 0.13.0 restoring a session
  // with the document opens no update card (G6 run 47146292569)
  // stopped only once the session record no longer lists the document
  const stopped = at(
    /^STOP clean-opened$/,
    at(
      /^NODE session-drops --profile \S+\/ud --doc \S+migration-test-clean\.docx$/,
      at(/^CLOSE_TABS$/, firstOpen),
    ),
  )
  const nativeLs = at(/^NODE seed-native-ls --profile \S+\/ud --out \S+g6-ls-clean\.json$/, stopped)
  const seeded = at(
    /^NODE seed --profile .* --ls-file \S+g6-ls-clean\.json .*--macos-keychain-password-stdin$/,
    at(/^KEYCHAIN$/, nativeLs),
  )
  // started again as a person starts it, on Home, without the document
  // (G6 run 47141940504)
  // the update card made over Home before the document opens: 0.13.0 makes
  // none while a document's tab is in front (G6 run 47156524773)
  const secondOpen = at(
    /^OPEN$/,
    // handed to the running app as Finder hands it: Home's Recent row
    // pressed through Accessibility only selected it (G6 run 47162724170)
    at(
      /^OPEN_FILE \S+ migration-test-clean\.docx$/,
      at(
        /^OFFER 0\.13\.0 0\.13\.1$/,
        // the origin's store holds the marker before the update: it leaves the cache
        at(
          /^NODE release-native-ls --profile \S+\/ud --ls-file \S+g6-ls-clean\.json --wait-storage-seconds \d+$/,
          at(/^START$/, at(/^RESULT \[clean\] seeded$/, seeded)),
        ),
      ),
    ),
  )
  at(/^UI_UPDATE 0\.13\.0 0\.13\.1$/, secondOpen)

  const unsaved = run('unsaved', { mode: 'unsaved' })
  assert.equal(unsaved.status, 0, unsaved.stderr + unsaved.stdout)
  assert.match(unsaved.stdout, /^UNSAVED 0\.13\.0$/m)

  const failed = run('open-fails', { openFails: true })
  assert.notEqual(failed.status, 0, failed.stdout)
  assert.match(failed.stdout, /DIAG clean-origin-open/)
  assert.match(
    failed.stdout,
    /RESULT FAILED: \[clean\] the 0\.13\.0 app did not open the document into its recent list/,
  )
  assert.doesNotMatch(failed.stdout, /seed-native-ls|UI_UPDATE/)

  // a session that would reopen the document is not stopped and seeded
  const kept = run('session-kept', { sessionKept: true })
  assert.notEqual(kept.status, 0, kept.stdout)
  assert.match(
    kept.stdout,
    /RESULT FAILED: \[clean\] the 0\.13\.0 app would reopen the document at its next start: the session record lists it/,
  )
  assert.doesNotMatch(kept.stdout, /STOP clean-opened|seed-native-ls/)

  // an origin that did not take the marker into its store is not updated
  const unreleased = run('release-fails', { releaseFails: true })
  assert.notEqual(unreleased.status, 0, unreleased.stdout)
  assert.match(unreleased.stdout, /DIAG clean-origin-release/)
  assert.doesNotMatch(unreleased.stdout, /OFFER|UI_UPDATE/)
})

test('the unsaved-changes path of a Tauri origin types, reads and installs through the native UI driver', (t) => {
  if (process.platform === 'win32') return
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-tauri-unsaved-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const doc = join(root, 'doc.docx')
  writeFileSync(doc, 'docx')
  const fns = [
    'unsaved_prompt',
    'origin_dirty',
    'origin_editor',
    'origin_update',
    'origin_offers_once',
    'origin_reopen_dirty',
    'quit_done',
    'append_line',
  ]
    .map((name) => extractFunction(macRunner, name))
    .join('\n')
  const run = (installed, exitStatus = 0) =>
    runStrict(`
out="${root}"
ud="${root}"
app=/Applications/SeuOffice.app
origin=tauri
to_version=0.13.1
result() { printf 'RESULT %s\\n' "$1"; }
unsaved_fail() { echo "FAIL $1: $2"; exit 1; }
probe() { echo "PROBE $1"; }
# the editor reads and answers go to /dev/null or a file: they are recorded on fd 3
exec 3>&1
mac_ui_type() { echo "TYPE $1" >&3; }
mac_ui_editor() { echo "EDITOR $1" >&3; }
mac_ui_update() { echo "UI_UPDATE $1 $2" >&3; }
prompt_up() { echo "Save|Don't Save|Cancel" >"$out/ui-buttons.txt"; }
prompt_gone() { :; }
wait_until() { local n=$(($1 * 10)); shift; while [ "$n" -gt 0 ]; do "$@" && return 0; command sleep 0.1; n=$((n - 1)); done; return 1; }
sleep() { :; }
app_alive() { :; }
no_install_began() { :; }
screencapture() { :; }
# the app: a process of this shell that ends with $exit_status when Don't Save lets it quit
exit_status=${exitStatus}
bash -c 'trap "exit $0" TERM; while :; do sleep 0.1; done' "$exit_status" &
app_pid=$!
trap 'kill "$app_pid" 2>/dev/null || true' EXIT
ui_click() { echo "CLICK $1" >&3; [ "$1" != "Don't Save" ] || kill -TERM "$app_pid"; }
doc_has() { :; }
ask_quit() { echo QUIT >&3; }
start_candidate_app() { echo "START$*" >&3; }
mac_ui_offer() { echo "OFFER $1 $2" >&3; }
open() { echo "OPEN_FILE $(basename "$3")" >&3; }
mac_ui_open() { echo "OPEN $(basename "$1")" >&3; }
${fns}
unsaved_prompt "${doc}" MARK ${installed}
`)
  const stepsOf = (res) => {
    assert.equal(res.status, 0, res.stderr + res.stdout)
    assert.doesNotMatch(res.stdout, /PROBE/)
    return res.stdout
      .split('\n')
      .filter((line) => /^(TYPE|EDITOR|UI_UPDATE|CLICK|QUIT|START|OFFER|OPEN)/.test(line))
  }
  const steps = stepsOf(run('0.13.0'))
  // 0.13.0 offers no update again in a run that opened a document (G6 run
  // 47169629755): after Cancel it quits without saving and starts again,
  // takes the offer on Home, opens and types, and the Save round follows
  assert.deepEqual(steps, [
    'TYPE MARK',
    'UI_UPDATE 0.13.0 0.13.1',
    'EDITOR MARK',
    'CLICK Cancel',
    'EDITOR MARK',
    'QUIT',
    "CLICK Don't Save",
    'START',
    'OFFER 0.13.0 0.13.1',
    'OPEN_FILE doc.docx',
    'OPEN doc.docx',
    'TYPE MARK',
    'UI_UPDATE 0.13.0 0.13.1',
    'EDITOR MARK',
    'CLICK Save',
  ])
  // the quit after Don't Save must be a clean one
  const crashed = run('0.13.0', 3)
  assert.notEqual(crashed.status, 0, crashed.stdout)
  assert.match(
    crashed.stdout,
    /^FAIL reopen-exit: the app ended with exit status 3 after Don't Save$/m,
  )
  assert.doesNotMatch(crashed.stdout, /^START/m)
  // a release without the defect keeps both rounds in one run
  assert.deepEqual(stepsOf(run('0.13.1')), [
    'TYPE MARK',
    'UI_UPDATE 0.13.1 0.13.1',
    'EDITOR MARK',
    'CLICK Cancel',
    'EDITOR MARK',
    'UI_UPDATE 0.13.1 0.13.1',
    'EDITOR MARK',
    'CLICK Save',
  ])
})

// Run 46421341090 and a probe on a hosted macOS runner: as root,
// `security remove-trusted-cert -d` raises a SecurityAgent prompt nobody can
// answer and never returns, so the certificate stayed; `security
// delete-certificate -Z <SHA-1>` on System.keychain returns at once and the
// admin domain then reports no trust settings for it.
test('the temporary proxy CA is removed by deleting its certificate as root, never through the prompting trust removal, and residue still fails', (t) => {
  if (process.platform === 'win32') return
  const fnTimeout = extractFunction(macRunner, 'run_with_timeout')
  const fnCaPresent = extractFunction(macRunner, 'proxy_ca_present')
  const fnCleanupTls = extractFunction(macRunner, 'cleanup_proxy_tls')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-ca-delete-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const binDir = join(root, 'bin')
  const caFile = join(root, 'ca.pem')
  const installed = join(root, 'installed')
  const calls = join(root, 'calls.log')
  mkdirSync(binDir)
  writeFileSync(caFile, 'dummy-ca\n')
  writeStub(join(binDir, 'sudo'), sudoPassthroughStub)
  writeStub(
    join(binDir, 'security'),
    `#!/bin/sh
printf '%s\\n' "$*" >> "${calls}"
case "$1" in
  remove-trusted-cert) sleep 60 ;;
  delete-certificate)
    [ "$2" = -Z ] && [ "$3" = "$CA_SHA1" ] && [ "$4" = /Library/Keychains/System.keychain ] || exit 2
    [ "\${DELETE_FAILS:-}" = 1 ] && exit 1
    rm -f "${installed}"
    exit 0 ;;
  find-certificate)
    [ -f "${installed}" ] || exit 44
    printf 'SHA-1 hash: %s\\n    "labl"<blob>="SeuOffice Migration Runner CA"\\n' "$CA_SHA1"
    exit 0 ;;
  dump-trust-settings)
    if [ -f "${installed}" ]; then printf 'Number of trusted certs = 1\\nCert 0: SeuOffice Migration Runner CA\\n'; exit 0; fi
    echo 'SecTrustSettingsCopyCertificates: No Trust Settings were found.' >&2
    exit 1 ;;
esac
exit 0
`,
  )
  const sha1 = 'FA702853192515C32766D8CD0B7AFEDA71BB5700'
  const run = (env, sha = sha1) => {
    writeFileSync(installed, '')
    writeFileSync(calls, '')
    const startedAt = Date.now()
    const res = runStrict(
      `
proxy_ca="${caFile}"
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1="${sha}"
proxy_ca_installed=true
cleanup_failed=
CLEANUP_PROXY_TLS_TIMEOUT=20
result() { printf 'RESULT %s\\n' "$1"; }
${boundedGroupSh}
${fnTimeout}
${fnCaPresent}
${fnCleanupTls}
rc=0
cleanup_proxy_tls || rc=$?
echo "RC=$rc INSTALLED=$proxy_ca_installed FAILED=$cleanup_failed"
`,
      { env: { PATH: `${binDir}:${process.env.PATH ?? ''}`, CA_SHA1: sha1, ...env } },
    )
    return { res, elapsedMs: Date.now() - startedAt, calls: readFileSync(calls, 'utf8') }
  }

  const ok = run({})
  assert.equal(ok.res.status, 0, ok.res.stderr + ok.res.stdout)
  assert.match(ok.res.stdout, /RC=0 INSTALLED=false FAILED=$/m, ok.res.stdout)
  // A step stuck on the prompt lasts until the inner deadline (17s); a slow
  // runner finishes the whole prompt-free cleanup far below it.
  assert.ok(ok.elapsedMs < 12000, `cleanup waited on a prompt (${ok.elapsedMs}ms)`)
  assert.doesNotMatch(ok.calls, /remove-trusted-cert/)

  const kept = run({ DELETE_FAILS: '1' })
  assert.match(
    kept.res.stdout,
    /RC=1 INSTALLED=true FAILED=temporary proxy CA cleanup failed/,
    kept.res.stdout,
  )

  const unknown = run({}, '')
  assert.match(unknown.res.stdout, /RC=1 INSTALLED=true /, unknown.res.stdout)
  assert.doesNotMatch(unknown.calls, /delete-certificate/)
})

test('the native UI driver waits for a just-started process instead of failing it as a usage error', (t) => {
  // Compiles and runs the real driver, so it needs macOS with a Swift toolchain.
  if (process.platform !== 'darwin') return
  const swift = macRunner.match(/cat <<'SWIFT' >"\$swift_src"[^\n]*\n([\s\S]*?)^SWIFT$/m)?.[1]
  assert.ok(swift, 'driver source not found in mac-runner.sh')
  const dir = mkdtempSync(join(tmpdir(), 'mac-ui-driver-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  writeFileSync(join(dir, 'mac-ui.swift'), swift)
  const built = spawnSync(
    '/usr/bin/xcrun',
    ['swiftc', join(dir, 'mac-ui.swift'), '-o', join(dir, 'mac-ui')],
    {
      encoding: 'utf8',
      timeout: 600_000,
    },
  )
  if (built.error || built.status !== 0) {
    t.skip(`no Swift toolchain: ${built.error?.message ?? built.stderr}`)
    return
  }
  const driver = join(dir, 'mac-ui')

  assert.equal(
    spawnSync(driver, ['check', 'not-a-pid', 'a', 'b']).status,
    2,
    'bad arguments stay a usage error',
  )

  // A process that never registers with Launch Services and exits after 2 s:
  // the driver must keep waiting for it, then say that it exited.
  const child = spawnSync('/bin/sh', ['-c', `sleep 2 & "${driver}" update $! 0.13.0 0.13.1`], {
    encoding: 'utf8',
    timeout: 60_000,
  })
  assert.equal(child.status, 1, child.stderr)
  assert.match(child.stderr, /exited before it registered as an application/)
  assert.doesNotMatch(child.stderr, /usage:/)
})

test('collect_crash_reports copies only the SeuOffice crash reports written since the run began', (t) => {
  if (process.platform === 'win32') return
  const fn = extractFunction(macRunner, 'collect_crash_reports')
  const root = mkdtempSync(join(tmpdir(), 'seuoffice-mac-crash-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const out = join(root, 'out')
  const user = join(root, 'user-reports')
  const system = join(root, 'system-reports')
  mkdirSync(out)
  mkdirSync(user)
  mkdirSync(system)
  writeFileSync(join(user, 'SeuOffice-2026-12-01-000000.ips'), 'old')
  const since = join(out, '.crash-since')
  // the mark is set after the old report and before the new ones
  spawnSync('/bin/bash', [
    '-c',
    `touch -t 202612010000 "${join(user, 'SeuOffice-2026-12-01-000000.ips')}" && touch -t 202612020000 "${since}"`,
  ])
  writeFileSync(join(user, 'SeuOffice-2026-12-02-033932.ips'), 'segv')
  writeFileSync(join(user, 'Finder-2026-12-02-033932.ips'), 'other app')
  writeFileSync(join(system, 'SeuOffice-2026-12-02-033933.ips'), 'system copy')

  const res = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `${fn}\nout="$1" crash_since="$2" crash_report_dirs="$3"\ncollect_crash_reports`,
      'collect',
      out,
      since,
      `${user}:${join(root, 'absent')}:${system}`,
    ],
    { encoding: 'utf8' },
  )
  assert.equal(res.status, 0, res.stderr)
  const copied = spawnSync('/bin/ls', [join(out, 'crash')], { encoding: 'utf8' })
    .stdout.split('\n')
    .filter(Boolean)
    .sort()
  assert.deepEqual(copied, ['SeuOffice-2026-12-02-033932.ips', 'SeuOffice-2026-12-02-033933.ips'])
  assert.match(res.stdout, /copied 2 SeuOffice crash report/)

  // nothing new: no crash folder needed, and the run is not failed
  const quiet = join(root, 'quiet')
  mkdirSync(quiet)
  const none = spawnSync(
    '/bin/bash',
    [
      '-euo',
      'pipefail',
      '-c',
      `${fn}\nout="$1" crash_since="$2" crash_report_dirs="$3"\ncollect_crash_reports`,
      'collect',
      quiet,
      join(out, 'crash', 'SeuOffice-2026-12-02-033933.ips'),
      join(root, 'absent'),
    ],
    { encoding: 'utf8' },
  )
  assert.equal(none.status, 0, none.stderr)
})

test('record_app_exit records a SIGSEGV of the app as a failure line and every status in app-exit.tsv', (t) => {
  if (process.platform === 'win32') return
  const fns = ['append_line', 'result', 'record_app_exit']
    .map((name) => extractFunction(macRunner, name))
    .join('\n')
  const out = mkdtempSync(join(tmpdir(), 'seuoffice-mac-exit-'))
  t.after(() => rmSync(out, { recursive: true, force: true }))
  const script = `${fns}
out="$1"
/bin/sh -c 'kill -SEGV $$' & app_pid=$!
while kill -0 "$app_pid" 2>/dev/null; do sleep 0.05; done
record_app_exit second-restart-install
/bin/sh -c 'exit 0' & clean=$!
while kill -0 "$clean" 2>/dev/null; do sleep 0.05; done
record_app_exit stop "$clean"
sleep 30 & running=$!
record_app_exit running "$running"
kill "$running"
`
  const res = spawnSync('/bin/bash', ['-euo', 'pipefail', '-c', script, 'exit', out], {
    encoding: 'utf8',
  })
  assert.equal(res.status, 0, res.stderr)
  const lines = readFileSync(join(out, 'result.txt'), 'utf8').trim().split('\n')
  assert.equal(lines.length, 1, 'only the status that is not 0 is a result line')
  assert.match(
    lines[0],
    /ended with exit status 139, signal 11 \(SIGSEGV\) \(second-restart-install\)$/,
  )
  const statuses = readFileSync(join(out, 'app-exit.tsv'), 'utf8')
    .trim()
    .split('\n')
    .map((line) => line.split('\t'))
  assert.deepEqual(
    statuses.map(([label, , rc]) => [label, rc]),
    [
      ['second-restart-install', '139'],
      ['stop', '0'],
    ],
  )
})

test('the exit trap and diagnose collect crash reports and the quit records the exit status', () => {
  const trap = macRunner.match(/^trap 'exit_rc=\$\?;[^\n]*' EXIT$/m)?.[0] ?? ''
  assert.match(
    trap,
    /force_stop; record_app_exit exit; sleep "\$\{CRASH_REPORT_SETTLE:-5\}"; collect_crash_reports;/,
  )
  assert.ok(
    trap.indexOf('collect_crash_reports') < trap.indexOf('cleanup_work'),
    'reports are copied before the work folder goes',
  )
  assert.match(extractFunction(macRunner, 'diagnose'), /\n {2}collect_crash_reports\n/)
  assert.match(
    extractFunction(macRunner, 'settle_quit'),
    /record_app_exit "\$label" "\$\{quit_target:-\}"/,
  )
})
