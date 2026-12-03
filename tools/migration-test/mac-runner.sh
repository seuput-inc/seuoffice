#!/usr/bin/env bash
# The migration acceptance test of decision 0029 on a macOS runner: the path
# of win-desktop.ps1 without the faults. Install the Electron release FROM in
# /Applications, open a mock document, seed data, point the updater at a
# local feed offering TO_ZIP, update through the app's dialog (mac-update.ts
# stages and swaps the bundle), and check the updated app shows the data.
#
#   mac-runner.sh <from tag> <to zip> <to version> <out dir> <next zip> <next version> [to receipt] [next receipt]
#
# Two updates are made from the same release, each in a profile of its own:
#   clean    the mock document is open and unchanged at "Restart & Install"
#   unsaved  text is typed into the open document first: the app must ask whether
#            to save, stay running at the question, and keep the text. "Cancel"
#            answers it once (the app and the text stay); "Save" the second time,
#            and the update goes on. The note on a quit that needed a second
#            request is below. The second update (NEXT_ZIP) follows this one.
#
# Every quit is judged by quit-policy.mjs by the version that quits: up to 0.12.43
# a quit with a Word tab open left the process running (the shell window's close
# prompt called the quit off, and macOS does not quit on its last window closing),
# so one second quit request is allowed and recorded as a note; from 0.12.44 the
# first request must end the app.
#
# The bundle is signed again ad hoc after app-update.yml is rewritten; the
# AI key is seeded after that, so the keychain item belongs to the signed
# app (decision 0029 (b): a new signature asks once, as every update does).
#
# The question about unsaved changes is a native sheet: it is read and answered through
# System Events (the runner must allow it to control the app). Without that the run
# fails and says what the system answered.
set -euo pipefail
from=$1 to_zip=$2 to_version=$3 out=$4 next_zip=$5 next_version=$6
to_receipt=${7:-} next_receipt=${8:-}
# The host guard comes before every deletion or system change: run by mistake on
# a developer machine, the script must leave everything as it was.
[ "${GITHUB_ACTIONS:-}" = true ] && [ "${RUNNER_ENVIRONMENT:-}" = github-hosted ] && [ -n "${RUNNER_TEMP:-}" ] || { echo "Migration requires a GitHub-hosted runner and RUNNER_TEMP" >&2; exit 1; }
# 0 only when the path is proven absent (lstat says ENOENT); 1 when it exists;
# 2 when its absence cannot be checked (a parent without permission, an I/O
# error). `[ -e ]` reads an unreadable parent as absence, which hid residue.
path_absent() {
  node -e '
    try {
      require("node:fs").lstatSync(process.argv[1])
      process.exit(1)
    } catch (error) {
      process.exit(error.code === "ENOENT" ? 0 : 2)
    }
  ' "$1"
}
# Invalidate an earlier run's receipt and the evidence it was built from before
# anything can fail, so only a run that passes end to end leaves result.json.
if [ -d "$out" ]; then
  for stale in result.json result.json.tmp result.txt to-yml-evidence.json next-yml-evidence.json to-receipt.json next-receipt.json; do
    rm -f -- "$out/$stale" 2>/dev/null || true
    if ! path_absent "$out/$stale"; then
      echo "Cannot invalidate the earlier run's $out/$stale" >&2
      exit 1
    fi
  done
fi
default_ud="$HOME/Library/Application Support/seuoffice"
default_webkit="$HOME/Library/WebKit/com.seuput.seuoffice"
ud="$default_ud"
# Keep SEUOFFICE_USER_DATA unset for default-profile runs so Tauri uses the
# default WKWebView data store (~/Library/WebKit/com.seuput.seuoffice/WebsiteData/Default)
# that g6-profile.mjs verifies, rather than a named per-env identifier store.
unset SEUOFFICE_USER_DATA
here=$(cd "$(dirname "$0")" && pwd)
app=/Applications/SeuOffice.app
bundle_id=com.seuput.seuoffice
port=9229
# how long the first quit request has to end the app
first_window=${QUIT_FIRST_WINDOW:-30}
work_dir="$RUNNER_TEMP/migration-work-$$"
mkdir -p "$out" "$work_dir/from"
: >"$out/notes.tsv"
# Crash evidence: macOS writes a crashed app's report (.ips) to DiagnosticReports. Reports
# newer than this mark are copied into $out/crash, which the job uploads (run 46802877664
# lost the report of a SIGSEGV with its runner). The mark is a hidden file: not uploaded.
crash_since="$out/.crash-since"
: >"$crash_since"
crash_report_dirs=${G6_CRASH_REPORT_DIRS:-"$HOME/Library/Logs/DiagnosticReports:/Library/Logs/DiagnosticReports"}
[ -z "$to_receipt" ] || cp "$to_receipt" "$out/to-receipt.json"
[ -z "$next_receipt" ] || cp "$next_receipt" "$out/next-receipt.json"
# A refused write of the summary or of evidence the receipt is built from (a
# read-only file, a full disk) is recorded in write_failed, which blocks the
# passing receipt even where the caller ignores the status.
write_failed=
append_line() {
  if ! printf '%s\n' "$2" >>"$1"; then
    write_failed="${write_failed:+${write_failed}; }$1"
    echo "Cannot write $1" >&2
    return 1
  fi
}
result() {
  local rc=0
  append_line "$out/result.txt" "$1" || rc=$?
  echo "== $1" || rc=$?
  return "$rc"
}
assert_default_paths_absent() {
  if ! node - "$default_ud" "$default_webkit" <<'NODE'
const fs = require('node:fs')
const path = require('node:path')
const targets = process.argv.slice(2)
for (let i = 0; i < targets.length; i++) {
  const target = targets[i]
  const parent = path.dirname(target)
  if (!path.isAbsolute(target)) throw new Error(`non-absolute default path: ${target}`)
  if (i === 0 || fs.existsSync(parent)) {
    if (fs.realpathSync(parent) !== parent) throw new Error(`ambiguous default parent: ${parent}`)
    fs.readdirSync(parent)
  }
  try {
    fs.lstatSync(target)
    throw new Error(`default SeuOffice path already exists: ${target}`)
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
}
NODE
  then
    result "BLOCKED: cannot prove the default profile and WebKit store absent"
    exit 1
  fi
}
assert_default_paths_absent
result "ephemeral runner default profile: $default_ud; initially absent"
result "ephemeral runner default WebKit store: $default_webkit; initially absent"
if ! path_absent "$app"; then
  result "BLOCKED: $app already exists or cannot be proven absent"
  exit 1
fi
probe() { node "$here/probe.mjs" "$@" --port "$port"; }
# --use-mock-keychain: the updated bundle carries another code signature than the
# ad hoc one the old app sealed its AI key under, and macOS then asks to allow
# the keychain item; nobody is there to click on a runner. Run 43435143003: the
# updated app listened on the debugging port for five minutes and never logged
# "running", the state of a main process waiting on that prompt. A real update
# keeps the signature, so the prompt belongs to the harness, not to the update.
# Every launch uses the same mock, so the key sealed before the update is still
# opened by the updated app.
secrets_dir="$RUNNER_TEMP/g6-secrets-$$"
keychain_pw_file="$secrets_dir/g6-keychain.pw"
proxy_ca=
proxy_ca_cn="SeuOffice Migration Runner CA"
proxy_ca_sha1=
proxy_cert=
proxy_key=
proxy_ca_installed=false
proxy_active=false
cleanup_failed=
# set only when the run reaches its end; never read from the environment
run_passed=false

ensure_secrets_dir() {
  (umask 077; mkdir -p "$secrets_dir" && chmod 700 "$secrets_dir")
}

# macOS has no GNU timeout; enforce a hard wall-clock limit over a detached
# process group so EXIT cleanup and authorization-sensitive commands (security,
# osascript, sudo) and their entire child tree can never stall a job until
# GitHub Actions' 60-minute timeout (run 46357919847). When the command ends,
# whatever it left in its group is killed, and the group must be empty before
# returning: 124 on timeout, 125 when a process of the group survived. A
# survivor always yields 125, whatever the command exited with: callers read
# some codes (security's 44) as a proven absence.
run_with_timeout() {
  local seconds=$1; shift
  node -e '
    const { spawn } = require("node:child_process")
    const ms = Math.max(1, Number(process.argv[1]) * 1000)
    const [cmd, ...args] = process.argv.slice(2)
    const child = spawn(cmd, args, { stdio: "inherit", detached: true })
    let timedOut = false
    let finishing = false
    const killTree = (sig) => {
      if (child.pid) {
        try { process.kill(-child.pid, sig) } catch {}
      }
      try { child.kill(sig) } catch {}
    }
    const groupGone = () => {
      try {
        process.kill(-child.pid, 0)
        return false
      } catch (err) {
        return err.code === "ESRCH"
      }
    }
    const finish = (code) => {
      if (finishing) return
      finishing = true
      if (!child.pid) process.exit(code)
      killTree("SIGKILL")
      const deadline = Date.now() + 3000
      const poll = () => {
        if (groupGone()) process.exit(code)
        if (Date.now() > deadline) {
          process.stderr.write(`run_with_timeout: processes of ${cmd} survived the end of the command\n`)
          process.exit(125)
        }
        killTree("SIGKILL")
        setTimeout(poll, 50)
      }
      poll()
    }
    process.on("SIGTERM", () => killTree("SIGTERM"))
    process.on("SIGINT", () => killTree("SIGINT"))
    const timer = setTimeout(() => {
      timedOut = true
      killTree("SIGTERM")
      setTimeout(() => finish(124), 1000).unref()
    }, ms)
    timer.unref()
    child.on("error", (err) => {
      clearTimeout(timer)
      process.stderr.write(`run_with_timeout: ${err.message}\n`)
      process.exit(127)
    })
    child.on("exit", (code, signal) => {
      clearTimeout(timer)
      finish(timedOut ? 124 : (code ?? (signal ? 128 : 1)))
    })
  ' "$seconds" "$@"
}

# One command under a deadline; a missed deadline or a surviving process is
# recorded in timeout_failed, which blocks the passing receipt even when the
# caller tolerates the exit status.
run_bounded() {
  local label=$1 seconds=$2 rc=0
  shift 2
  run_with_timeout "$seconds" "$@" || rc=$?
  if [ "$rc" -eq 124 ]; then
    timeout_failed="${timeout_failed:+${timeout_failed}; }$label exceeded ${seconds}s"
    result "FAILED: $label timed out after ${seconds}s"
  elif [ "$rc" -eq 125 ]; then
    timeout_failed="${timeout_failed:+${timeout_failed}; }$label left processes running"
    result "FAILED: $label left processes running after it ended"
  fi
  return "$rc"
}
timeout_failed=

# The root side of a privileged step, run as `sudo -n /bin/sh -c "$bounded_group_sh"
# _ <seconds> <command...>`. The command runs in a process group of its own (set
# -m), so a missed deadline, or a TERM that sudo relays from run_with_timeout,
# kills every process of its tree: killing only the shell that started it left
# security running as root. The group must be empty before the shell exits;
# exit 125 when it is not.
bounded_group_sh='
limit=$1
shift
set -m
"$@" </dev/null >/dev/null 2>&1 &
job=$!
(sleep "$limit"; kill -TERM -- "-$job" 2>/dev/null; sleep 1; kill -KILL -- "-$job" 2>/dev/null) </dev/null >/dev/null 2>&1 &
watcher=$!
set +m
reap() {
  kill -KILL -- "-$watcher" 2>/dev/null
  wait "$watcher" 2>/dev/null
  kill -KILL -- "-$job" 2>/dev/null
  n=0
  while kill -0 -- "-$job" 2>/dev/null; do
    n=$((n + 1))
    [ "$n" -ge 30 ] && return 1
    kill -KILL -- "-$job" 2>/dev/null
    sleep 0.1
  done
  return 0
}
trap "reap; exit 143" TERM INT HUP
wait "$job"
rc=$?
reap || exit 125
exit "$rc"
'

setup_proxy_tls() {
  if [ "$proxy_ca_installed" = true ]; then return 0; fi
  ensure_secrets_dir
  local tls_dir="$secrets_dir/proxy-tls"
  local openssl_timeout=${OPENSSL_TIMEOUT:-60}
  (umask 077; mkdir -p "$tls_dir" && chmod 700 "$tls_dir")
  proxy_ca="$tls_dir/ca.pem"
  proxy_cert="$tls_dir/server.pem"
  proxy_key="$tls_dir/server.key"
  run_bounded "temporary proxy CA generation" "$openssl_timeout" openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
    -subj "/CN=$proxy_ca_cn" \
    -keyout "$tls_dir/ca.key" -out "$proxy_ca" 2>/dev/null || {
    result "FAILED: could not generate temporary proxy CA"
    return 1
  }
  local fingerprint
  fingerprint=$(run_bounded "temporary proxy CA fingerprint" "$openssl_timeout" openssl x509 -in "$proxy_ca" -noout -fingerprint -sha1) || {
    result "FAILED: could not compute temporary proxy CA SHA-1 fingerprint"
    return 1
  }
  proxy_ca_sha1=$(printf '%s\n' "${fingerprint#*=}" | tr -d ':' | tr '[:lower:]' '[:upper:]')
  if [ -z "$proxy_ca_sha1" ]; then
    result "FAILED: could not compute temporary proxy CA SHA-1 fingerprint"
    return 1
  fi
  printf 'subjectAltName=DNS:github.com,DNS:api.github.com\n' >"$tls_dir/server.ext"
  run_bounded "temporary proxy server key generation" "$openssl_timeout" openssl req -newkey rsa:2048 -nodes \
    -subj '/CN=github.com' \
    -keyout "$proxy_key" -out "$tls_dir/server.csr" 2>/dev/null || {
    result "FAILED: could not generate temporary proxy server key"
    return 1
  }
  run_bounded "temporary proxy server certificate signing" "$openssl_timeout" openssl x509 -req -in "$tls_dir/server.csr" -CA "$proxy_ca" -CAkey "$tls_dir/ca.key" \
    -CAcreateserial -days 1 -extfile "$tls_dir/server.ext" -out "$proxy_cert" 2>/dev/null || {
    result "FAILED: could not sign temporary proxy server certificate"
    return 1
  }
  local timeout=${SETUP_PROXY_TLS_TIMEOUT:-30}
  local inner_timeout=$((timeout > 3 ? timeout - 3 : 1))
  # Mark installed before invoking sudo so EXIT always attempts removal and
  # verifies absence even if add-trusted-cert partially wrote before timing out.
  proxy_ca_installed=true
  if ! run_with_timeout "$timeout" sudo -n /bin/sh -c "$bounded_group_sh" _ "$inner_timeout" \
    security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain "$proxy_ca" </dev/null; then
    result "FAILED: timed out or failed installing temporary proxy CA ($proxy_ca_cn / $proxy_ca_sha1)"
    return 1
  fi
}

# Returns 0 if the owned temporary CA (by SHA-1 or CN) is still present in
# System.keychain or admin trust settings, or if verification itself fails;
# returns 1 only when absence is explicitly confirmed. The listings are matched
# with shell patterns, not `printf | grep -q`: grep -q exits at the first match,
# printf then dies of SIGPIPE on a long listing, and pipefail turned a CA that
# was found into an absent one.
proxy_ca_present() {
  local cert_out trust_out upper cert_rc=0 trust_rc=0
  cert_out=$(run_with_timeout 10 security find-certificate -a -Z -c "$proxy_ca_cn" /Library/Keychains/System.keychain 2>/dev/null </dev/null) || cert_rc=$?
  if [ "$cert_rc" -ne 0 ] && [ "$cert_rc" -ne 44 ]; then
    return 0
  fi
  upper=$(printf '%s\n' "$cert_out" | tr '[:lower:]' '[:upper:]')
  case "$upper" in *"${proxy_ca_sha1:-}"*) [ -z "${proxy_ca_sha1:-}" ] || return 0 ;; esac
  case "$cert_out" in *"${proxy_ca_cn:-}"*) [ -z "${proxy_ca_cn:-}" ] || return 0 ;; esac
  trust_out=$(run_with_timeout 10 security dump-trust-settings -d 2>&1 </dev/null) || trust_rc=$?
  # A listing cut by the deadline (124), a surviving process (125) or a command
  # that never ran (127) proves nothing, whatever text it printed first.
  case "$trust_rc" in 124|125|127) return 0 ;; esac
  if [ "$trust_rc" -ne 0 ]; then
    case "$trust_out" in *"No Trust Settings were found"*) return 1 ;; esac
    return 0
  fi
  case "$trust_out" in *"${proxy_ca_cn:-}"*) [ -z "${proxy_ca_cn:-}" ] || return 0 ;; esac
  upper=$(printf '%s\n' "$trust_out" | tr '[:lower:]' '[:upper:]')
  case "$upper" in *"${proxy_ca_sha1:-}"*) [ -z "${proxy_ca_sha1:-}" ] || return 0 ;; esac
  return 1
}

cleanup_proxy_tls() {
  if [ "$proxy_ca_installed" != true ]; then return 0; fi
  local timeout=${CLEANUP_PROXY_TLS_TIMEOUT:-15}
  local inner_timeout=$((timeout > 3 ? timeout - 3 : 1))
  local remove_rc=0
  if [ -n "${proxy_ca_sha1:-}" ]; then
    # Delete the certificate by its SHA-1 as root. `security remove-trusted-cert
    # -d` is not used: on hosted runners it raises a SecurityAgent prompt even
    # as root, never returns and leaves the certificate (run 46421341090). With
    # the certificate gone the admin domain reports no trust settings for it;
    # the inert record keyed by its SHA-1 cannot be removed without that prompt
    # and nothing can match it once the certificate and its key are deleted.
    # Bounded both inside sudo (root kills the whole security tree) and outside
    # via run_with_timeout so a stuck SecurityAgent never hangs EXIT.
    run_with_timeout "$timeout" sudo -n /bin/sh -c "$bounded_group_sh" _ "$inner_timeout" \
      security delete-certificate -Z "$proxy_ca_sha1" /Library/Keychains/System.keychain \
      >/dev/null 2>&1 </dev/null || remove_rc=$?
  else
    remove_rc=1
  fi
  if [ "$remove_rc" -ne 0 ] || proxy_ca_present; then
    cleanup_failed="${cleanup_failed:+${cleanup_failed}; }temporary proxy CA cleanup failed or CA still present ($proxy_ca_cn / ${proxy_ca_sha1:-unknown})"
    if declare -F result >/dev/null 2>&1; then
      result "FAILED: temporary proxy CA cleanup failed or CA still present ($proxy_ca_cn / ${proxy_ca_sha1:-unknown})"
    fi
    return 1
  fi
  proxy_ca_installed=false
  return 0
}

# Removes each path and proves it gone; a removal error, a residual path or an
# absence that cannot be checked is a cleanup failure (cleanup_failed).
remove_paths_verified() {
  local label=$1 path residual=
  shift
  for path in "$@"; do
    [ -n "$path" ] || continue
    rm -rf -- "$path" 2>/dev/null || true
    if ! path_absent "$path"; then
      residual="${residual:+${residual}, }$path"
    fi
  done
  if [ -n "$residual" ]; then
    cleanup_failed="${cleanup_failed:+${cleanup_failed}; }$label cleanup failed, still present or not verifiable ($residual)"
    result "FAILED: $label cleanup failed, still present or not verifiable ($residual)"
    return 1
  fi
  return 0
}

cleanup_secrets() {
  remove_paths_verified "secret files" "${secrets_dir:-}"
}

cleanup_work() {
  remove_paths_verified "work dir" "${work_dir:-}"
}

stop_feed_server() {
  if [ -n "${feed:-}" ]; then
    kill "$feed" 2>/dev/null || true
    local i
    for i in 1 2 3 4 5; do
      kill -0 "$feed" 2>/dev/null || break
      sleep 0.2
    done
    kill -9 "$feed" 2>/dev/null || true
    wait "$feed" 2>/dev/null || true
    feed=
  fi
}

wait_proxy_ready() {
  local i
  for i in $(seq 50); do
    if curl -fsS --max-time 2 http://127.0.0.1:8765/__health >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.2
  done
  result "FAILED: isolated GitHub HTTPS proxy did not become ready on 127.0.0.1:8765"
  exit 1
}

start_feed_server() {
  local dir=$1 version=$2 log_file=$3 prev_version=${4:-} prev_dir=${5:-}
  stop_feed_server
  if [ "$unmodified_mode" = true ]; then
    setup_proxy_tls
    proxy_active=true
    if [ -n "$prev_version" ] && [ -n "$prev_dir" ]; then
      node "$here/feed.mjs" proxy --dir "$dir" --port 8765 --version "$version" \
        --repo seuput-inc/seuoffice --cert "$proxy_cert" --key "$proxy_key" \
        --prev-version "$prev_version" --prev-dir "$prev_dir" >"$log_file" 2>&1 </dev/null &
    else
      node "$here/feed.mjs" proxy --dir "$dir" --port 8765 --version "$version" \
        --repo seuput-inc/seuoffice --cert "$proxy_cert" --key "$proxy_key" >"$log_file" 2>&1 </dev/null &
    fi
    feed=$!
    wait_proxy_ready
  else
    proxy_active=false
    node "$here/feed.mjs" serve --dir "$dir" --port 8765 >"$log_file" 2>&1 </dev/null &
    feed=$!
  fi
}

verify_channel_yml() {
  local log_file=$1 yml_path=$2 ver=$3 out_json=$4
  if [ -z "$yml_path" ]; then return 0; fi
  if [ "$unmodified_mode" = true ]; then
    node "$here/feed.mjs" verify-yml-log --log "$log_file" --yml "$yml_path" \
      --expected-url-prefix "https://github.com/seuput-inc/seuoffice/releases/download/v$ver/" >"$out_json"
  else
    node "$here/feed.mjs" verify-yml-log --log "$log_file" --yml "$yml_path" >"$out_json"
  fi
}

assert_default_profile_env() {
  if [ "$unmodified_mode" = true ]; then
    if [ "$ud" != "$default_ud" ]; then
      result "FAILED: unmodified candidate must use default profile ($default_ud), got $ud"
      exit 1
    fi
    if [ -n "${SEUOFFICE_USER_DATA:-}" ]; then
      result "FAILED: SEUOFFICE_USER_DATA must be unset for unmodified candidate so Tauri uses the default WKWebView store"
      exit 1
    fi
  fi
}

start_app() {
  assert_default_profile_env
  local -a env_cmd=(env)
  if [ "$ud" = "$default_ud" ]; then
    env_cmd+=(-u SEUOFFICE_USER_DATA)
  fi
  if [ "$unmodified_mode" = true ] && [ "$proxy_active" = true ]; then
    "${env_cmd[@]}" HTTPS_PROXY=http://127.0.0.1:8765 https_proxy=http://127.0.0.1:8765 \
      HTTP_PROXY=http://127.0.0.1:8765 http_proxy=http://127.0.0.1:8765 \
      NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost \
      NODE_EXTRA_CA_CERTS="$proxy_ca" \
      "$app/Contents/MacOS/SeuOffice" --remote-debugging-port=$port --use-mock-keychain \
      --proxy-server=http://127.0.0.1:8765 "$@" >>"$out/app.log" 2>&1 </dev/null &
    app_pid=$!
  else
    "${env_cmd[@]}" "$app/Contents/MacOS/SeuOffice" --remote-debugging-port=$port --use-mock-keychain "$@" >>"$out/app.log" 2>&1 </dev/null &
    app_pid=$!
  fi
}

# Launch the updated app (Tauri WKWebView) without Chromium CDP flags.
start_candidate_app() {
  assert_default_profile_env
  local -a env_cmd=(env)
  if [ "$ud" = "$default_ud" ]; then
    env_cmd+=(-u SEUOFFICE_USER_DATA)
  fi
  if [ "$unmodified_mode" = true ] && [ "$proxy_active" = true ]; then
    "${env_cmd[@]}" HTTPS_PROXY=http://127.0.0.1:8765 https_proxy=http://127.0.0.1:8765 \
      HTTP_PROXY=http://127.0.0.1:8765 http_proxy=http://127.0.0.1:8765 \
      NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost \
      NODE_EXTRA_CA_CERTS="$proxy_ca" \
      "$app/Contents/MacOS/SeuOffice" "$@" >>"$out/app.log" 2>&1 </dev/null &
    app_pid=$!
  else
    "${env_cmd[@]}" "$app/Contents/MacOS/SeuOffice" "$@" >>"$out/app.log" 2>&1 </dev/null &
    app_pid=$!
  fi
}

mac_ui_bin=
build_mac_ui_driver() {
  if [ -n "$mac_ui_bin" ] && [ -x "$mac_ui_bin" ]; then return 0; fi
  local swift_src="$work_dir/mac-ui.swift"
  mac_ui_bin="$work_dir/mac-ui"
  cat <<'SWIFT' >"$swift_src" || { result "FAILED: could not write the native macOS UI driver source"; return 1; }
import AppKit
import ApplicationServices

func stop(_ reason: String, _ code: Int32 = 1) -> Never {
    FileHandle.standardError.write(Data("mac-runner UI: \(reason)\n".utf8))
    exit(code)
}
let args = CommandLine.arguments
guard args.count == 5, ["check", "update", "open", "type", "editor", "close-tabs", "offer"].contains(args[1]), let pid = Int32(args[2]) else {
    stop("usage: mac-ui check|update|open|type|editor <pid> <arg3> <arg4>", 2)
}
// A process started from its executable is known to Launch Services only a
// moment after it starts, so a driver run right after the launch must wait
// for it (run 46561601889: the second update ran the driver at once and got
// no application for the pid)
var registered: NSRunningApplication?
let registerEnd = ProcessInfo.processInfo.systemUptime + 30
while registered?.bundleIdentifier == nil {
    guard kill(pid, 0) == 0 else { stop("process \(pid) exited before it registered as an application") }
    guard ProcessInfo.processInfo.systemUptime < registerEnd else {
        stop("process \(pid) did not register as an application within 30 s")
    }
    registered = NSRunningApplication(processIdentifier: pid)
    if registered?.bundleIdentifier == nil { Thread.sleep(forTimeInterval: 0.25) }
}
guard let app = registered, app.bundleIdentifier == "com.seuput.seuoffice" else {
    stop("process \(pid) is \(registered?.bundleIdentifier ?? "unknown"), not com.seuput.seuoffice", 2)
}
guard AXIsProcessTrusted() else { stop("Accessibility is not granted to the runner", 3) }
let target = AXUIElementCreateApplication(pid)
AXUIElementSetMessagingTimeout(target, 3)
_ = AXUIElementSetAttributeValue(target, "AXManualAccessibility" as CFString, kCFBooleanTrue)

func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success ? value : nil
}
func windows() -> [AXUIElement] {
    (attribute(target, "AXWindows") as? [AXUIElement] ?? []).filter { attribute($0, "AXMinimized") as? Bool != true }
}
func find(_ roots: [AXUIElement], _ roles: Set<String>, _ matches: (AXUIElement, String) -> Bool) -> AXUIElement? {
    var nodes = roots
    var index = 0
    while index < nodes.count && index < 6000 {
        let node = nodes[index]; index += 1
        guard let role = attribute(node, "AXRole") as? String, attribute(node, "AXHidden") as? Bool != true else { continue }
        if roles.contains(role), matches(node, role) { return node }
        if ["AXTextField", "AXTextArea", "AXSecureTextField"].contains(role) { continue }
        if let children = attribute(node, "AXChildren") as? [AXUIElement] { nodes.append(contentsOf: children) }
    }
    return nil
}
func named(_ roots: [AXUIElement], _ roles: Set<String>, _ names: [String]) -> AXUIElement? {
    find(roots, roles) { node, role in
        let keys = role == "AXStaticText" ? ["AXValue", "AXTitle", "AXDescription"] : ["AXTitle", "AXDescription"]
        return keys.contains { key in
            guard let value = attribute(node, key) as? String else { return false }
            return names.contains(value)
        }
    }
}
// WebKit exposes a role="button" row as one AXButton named after all its
// content (the row checkbox's "Select <name>" first) and hides its children
func row(_ roots: [AXUIElement], _ prefixes: [String]) -> AXUIElement? {
    find(roots, ["AXButton"]) { node, _ in
        ["AXTitle", "AXDescription"].contains { key in
            guard let value = attribute(node, key) as? String else { return false }
            return prefixes.contains { value.hasPrefix($0) }
        }
    }
}
func press(_ node: AXUIElement, _ label: String) {
    guard attribute(node, "AXEnabled") as? Bool != false,
          AXUIElementPerformAction(node, kAXPressAction as CFString) == .success else {
        stop("exposed control could not be pressed: \(label)", 3)
    }
}
func until(_ seconds: Double, _ reason: String, code: Int32 = 1, _ body: () -> Bool) {
    let end = ProcessInfo.processInfo.systemUptime + seconds
    repeat {
        if let front = NSWorkspace.shared.frontmostApplication?.bundleIdentifier,
           ["com.apple.SecurityAgent", "com.apple.LocalAuthentication.UIAgent",
            "com.apple.CoreServicesUIAgent", "com.apple.UserNotificationCenter"].contains(front) {
            stop("system authorization prompt (\(front)) requires user intervention", 3)
        }
        guard !app.isTerminated else { stop("installed application exited while waiting for \(reason)") }
        if body() { return }
        Thread.sleep(forTimeInterval: 0.4)
    } while ProcessInfo.processInfo.systemUptime < end
    stop("timed out waiting for \(reason)", code)
}
let button: Set<String> = ["AXButton"]
let text: Set<String> = ["AXStaticText", "AXHeading"]
// WebKit maps a button with aria-haspopup (Home's Settings) to AXPopUpButton
let control: Set<String> = ["AXButton", "AXPopUpButton"]
func click(_ labels: [String]) {
    until(30, labels[0]) {
        guard let node = named(windows(), control, labels) else { return false }
        press(node, labels[0]); return true
    }
}
func checkMenu() {
    if let front = NSWorkspace.shared.frontmostApplication?.bundleIdentifier,
       ["com.apple.SecurityAgent", "com.apple.LocalAuthentication.UIAgent",
        "com.apple.CoreServicesUIAgent", "com.apple.UserNotificationCenter"].contains(front) {
        stop("system authorization prompt (\(front)) requires user intervention", 3)
    }
    _ = app.activate()
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(target, kAXMenuBarAttribute as CFString, &value) == .success,
          let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { stop("no native menu bar", 3) }
    let bar = value as! AXUIElement
    guard let help = named([bar], ["AXMenuBarItem"], ["Help", "도움말"]) else { stop("Help menu unavailable", 3) }
    press(help, "Help")
    until(10, "Help > Check for Updates", code: 3) {
        guard let action = named([help], ["AXMenuItem"], ["Check for Updates…", "업데이트 확인…"]) else { return false }
        press(action, "Check for Updates"); return true
    }
}
func updateCard() -> AXUIElement? {
    windows().first { window in
        let titles = ["Software Update", "소프트웨어 업데이트"]
        return titles.contains(attribute(window, "AXTitle") as? String ?? "") ||
            named([window], ["AXWebArea"], titles) != nil
    }
}

// The text of a node and of what is under it: WebKit exposes a contenteditable
// page (the Word editor's .doc-page) as an AXTextArea whose value is its text
func textOf(_ node: AXUIElement) -> String {
    var parts: [String] = []
    var nodes = [node]
    var index = 0
    while index < nodes.count && index < 2000 {
        let next = nodes[index]; index += 1
        if let value = attribute(next, "AXValue") as? String { parts.append(value) }
        if let children = attribute(next, "AXChildren") as? [AXUIElement] { nodes.append(contentsOf: children) }
    }
    return parts.joined(separator: "\n")
}
// The open Word document's editor: the editable page that holds the document's text
func editor(_ docText: String) -> AXUIElement? {
    find(windows(), ["AXTextArea"]) { node, _ in textOf(node).contains(docText) }
}
// A click at the middle of the node, as a person makes it: WebKit exposes the
// shell's tab as a group with the document's name, which takes no AXPress
func click(_ node: AXUIElement) -> Bool {
    guard let position = attribute(node, "AXPosition"), let extent = attribute(node, "AXSize"),
          CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(extent) == AXValueGetTypeID() else { return false }
    var origin = CGPoint.zero, size = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &origin),
          AXValueGetValue(extent as! AXValue, .cgSize, &size), size.width > 0, size.height > 0 else { return false }
    let at = CGPoint(x: origin.x + size.width / 2, y: origin.y + size.height / 2)
    _ = app.activate()
    for type in [CGEventType.leftMouseDown, .leftMouseUp] {
        guard let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: at, mouseButton: .left) else { return false }
        event.post(tap: .cghidEventTap)
    }
    return true
}
// The shell's tab strip: a document's tab is a group with its name and a
// "Close tab" button; Home's tab has no such button
func closeTabButton() -> AXUIElement? { named(windows(), button, ["Close tab", "탭 닫기"]) }
func parent(_ node: AXUIElement) -> AXUIElement? {
    guard let value = attribute(node, "AXParent"), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    return (value as! AXUIElement)
}
func tabLabel(_ tab: AXUIElement) -> AXUIElement? { find([tab], ["AXStaticText"]) { _, _ in true } }
func documentTab() -> AXUIElement? { closeTabButton().flatMap(parent).flatMap(tabLabel) }
func homeTab() -> AXUIElement? {
    guard let strip = closeTabButton().flatMap(parent).flatMap(parent) else { return nil }
    for tab in attribute(strip, "AXChildren") as? [AXUIElement] ?? [] where closeButtonIn(tab) == nil {
        if let label = tabLabel(tab) { return label }
    }
    return nil
}
func closeButtonIn(_ tab: AXUIElement) -> AXUIElement? { named([tab], button, ["Close tab", "탭 닫기"]) }
// The open document's editor, its tab clicked to the front when another tab
// hides it (every 3 s at most)
var nextTabClick = 0.0
func frontEditor(_ docText: String) -> AXUIElement? {
    if let page = editor(docText) { return page }
    let now = ProcessInfo.processInfo.systemUptime
    if now >= nextTabClick, let tab = documentTab() { _ = click(tab); nextTabClick = now + 3 }
    return nil
}
// Types the text at the end of the editor, key by key as a person does
func typeInto(_ node: AXUIElement, _ text: String) {
    _ = app.activate()
    // the editor's window raised: the update card, a window of its own, may
    // hold the keyboard
    var window: AXUIElement? = node
    while let current = window, attribute(current, "AXRole") as? String != "AXWindow" { window = parent(current) }
    if let window { _ = AXUIElementPerformAction(window, kAXRaiseAction as CFString) }
    guard AXUIElementSetAttributeValue(node, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success else {
        stop("the Word editor did not take focus", 3)
    }
    let length = (attribute(node, "AXNumberOfCharacters") as? Int) ?? (textOf(node) as NSString).length
    var end = CFRange(location: length, length: 0)
    if let range = AXValueCreate(.cfRange, &end) {
        _ = AXUIElementSetAttributeValue(node, kAXSelectedTextRangeAttribute as CFString, range)
    }
    Thread.sleep(forTimeInterval: 0.5)
    let source = CGEventSource(stateID: .hidSystemState)
    for unit in Array(text.utf16) {
        var character = unit
        for down in [true, false] {
            guard let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else {
                stop("could not make a key event", 3)
            }
            event.keyboardSetUnicodeString(stringLength: 1, unicodeString: &character)
            event.postToPid(pid)
        }
        Thread.sleep(forTimeInterval: 0.05)
    }
}

until(60, "installed WKWebView accessible renderer", code: 3) {
    find(windows(), ["AXWebArea"]) { _, _ in true } != nil
}
if args[1] == "open" {
    // The document given at launch, open in its editor: what the app shows
    // first (the recovery list of a seeded unsaved copy, the first-run guide)
    // is answered as a person would, "Decide later" and "Skip". The shell
    // also reopens the tabs it had, and may show Home in front of the
    // document's tab (G6 run 47134060270): the tab is clicked.
    let docText = args[3]
    var skippedWelcome = false, handledRecovery = false
    until(120, "the document holding \(docText) open in its editor") {
        let roots = windows()
        if !handledRecovery,
           let recovery = named(roots, ["AXGroup", "AXSheet", "AXDialog"], ["Documents with unsaved content", "저장하지 않은 내용이 남아 있는 문서"]),
           let later = named([recovery], button, ["Decide later", "나중에 정하기"]) {
            press(later, "Decide later on recovery"); handledRecovery = true; return false
        }
        if !skippedWelcome, named(roots, text, ["Welcome to SeuOffice", "SeuOffice에 오신 것을 환영합니다"]) != nil,
           let skip = named(roots, button, ["Skip", "건너뛰기"]) {
            press(skip, "Skip onboarding"); skippedWelcome = true; return false
        }
        return frontEditor(docText) != nil
    }
} else if args[1] == "offer" {
    // 0.13.0 makes no update card once a document has been opened in the
    // run ("no parent window 1", G6 runs 47156524773 and 47159384207), and
    // Minimize closes the card it made. With Home in front the card is
    // waited for (the app's own check runs 15 s after start; the Help menu
    // asks after 30 s) and Update Now pressed, as a person does who takes
    // the offer when it comes; the card stays up while the document is
    // opened and edited, and the update step presses Restart & Install on it.
    let current = "v" + args[3], offered = "v" + args[4]
    let started = ProcessInfo.processInfo.systemUptime
    var asked = false, skippedWelcome = false, handledRecovery = false
    until(120, "the update card offering \(offered) over Home") {
        let roots = windows()
        if !handledRecovery,
           let recovery = named(roots, ["AXGroup", "AXSheet", "AXDialog"], ["Documents with unsaved content", "저장하지 않은 내용이 남아 있는 문서"]),
           let later = named([recovery], button, ["Decide later", "나중에 정하기"]) {
            press(later, "Decide later on recovery"); handledRecovery = true; return false
        }
        if !skippedWelcome, named(roots, text, ["Welcome to SeuOffice", "SeuOffice에 오신 것을 환영합니다"]) != nil,
           let skip = named(roots, button, ["Skip", "건너뛰기"]) {
            press(skip, "Skip onboarding"); skippedWelcome = true; return false
        }
        if let card = updateCard(), named([card], text, [current]) != nil, named([card], text, [offered]) != nil,
           let download = named([card], button, ["Update Now", "지금 업데이트"]) {
            press(download, "Update Now"); return true
        }
        if !asked, ProcessInfo.processInfo.systemUptime - started >= 30 { checkMenu(); asked = true }
        return false
    }
} else if args[1] == "close-tabs" {
    // Every document's tab closed, so that the next start comes up on Home
    until(30, "no document's tab left open") {
        guard let close = closeTabButton() else { return true }
        press(close, "Close tab"); Thread.sleep(forTimeInterval: 1); return false
    }
} else if args[1] == "type" {
    let docText = args[3], marker = args[4]
    var page: AXUIElement?
    until(60, "the Word editor holding \(docText)") {
        page = frontEditor(docText); return page != nil
    }
    typeInto(page!, marker)
    until(15, "the typed text \(marker) in the editor") {
        editor(docText).map { textOf($0).contains(marker) } ?? false
    }
} else if args[1] == "editor" {
    let docText = args[3], marker = args[4]
    until(10, "the text \(marker) in the open document's editor") {
        frontEditor(docText).map { textOf($0).contains(marker) } ?? false
    }
} else if args[1] == "update" {
    let current = "v" + args[3], offered = "v" + args[4]
    // The update card comes up over Home: with a document's tab in front the
    // check finds the update and nothing shows (G6 run 47138622386). Home is
    // brought to the front; the document stays open in its tab.
    if updateCard() == nil, let home = homeTab() { _ = click(home); Thread.sleep(forTimeInterval: 1) }
    if updateCard() == nil { checkMenu() }
    var downloadPressed = false, askedAgain = false
    let asked = ProcessInfo.processInfo.systemUptime
    until(300, "offered version \(offered) and Restart & Install") {
        guard let card = updateCard(), named([card], text, [current]) != nil,
              named([card], text, [offered]) != nil else {
            // a card put off earlier may stay folded away: asked once more
            if !askedAgain, ProcessInfo.processInfo.systemUptime - asked >= 15 { checkMenu(); askedAgain = true }
            return false
        }
        if let install = named([card], button, ["Restart & Install", "다시 시작 및 설치"]) {
            let result = AXUIElementPerformAction(install, kAXPressAction as CFString)
            guard [.success, .cannotComplete, .invalidUIElement].contains(result) else {
                stop("Restart & Install did not accept AXPress", 3)
            }
            return true
        }
        if named([card], button, ["Retry", "다시 시도", "Open Download Page", "다운로드 페이지 열기"]) != nil {
            stop("updater reported a failed download or manual installation")
        }
        if !downloadPressed, let download = named([card], button, ["Update Now", "지금 업데이트"]) {
            press(download, "Update Now"); downloadPressed = true
        }
        return false
    }
} else {
    let doc = args[3], expectedVersion = args[4]
    var skippedWelcome = false, minimizedCard = false, handledRecovery = false
    until(90, "document \(doc) in Home > Recent") {
        if !minimizedCard, let card = updateCard(), let later = named([card], button, ["Minimize", "최소화"]) {
            press(later, "Minimize update"); minimizedCard = true; return false
        }
        let roots = windows()
        if !handledRecovery,
           let recovery = named(roots, ["AXGroup", "AXSheet", "AXDialog"], ["Documents with unsaved content", "저장하지 않은 내용이 남아 있는 문서"]),
           let later = named([recovery], button, ["Decide later", "나중에 정하기"]) {
            press(later, "Decide later on recovery"); handledRecovery = true; return false
        }
        if !skippedWelcome, named(roots, text, ["Welcome to SeuOffice", "SeuOffice에 오신 것을 환영합니다"]) != nil,
           let skip = named(roots, button, ["Skip", "건너뛰기"]) {
            press(skip, "Skip onboarding"); skippedWelcome = true; return false
        }
        if let recent = named(roots, ["AXGroup", "AXLandmarkRegion"], ["Recent", "최근 사용"]) {
            if named([recent], ["AXCheckBox"], ["Select " + doc, doc + " 선택"]) != nil ||
                named([recent], text, [doc]) != nil ||
                row([recent], ["Select " + doc + " ", doc + " 선택 "]) != nil { return true }
        }
        for window in roots where named([window], text, ["Recent", "최근 사용"]) != nil {
            if named([window], ["AXCheckBox"], ["Select " + doc, doc + " 선택"]) != nil { return true }
        }
        return false
    }
    click(["Settings", "설정"])
    click(["About", "정보"])
    until(30, "Settings > About version \(expectedVersion)") {
        guard let dialog = named(windows(), ["AXGroup", "AXSheet", "AXDialog"], ["Settings", "설정"]) else { return false }
        return named([dialog], text, ["Version", "버전"]) != nil &&
            named([dialog], text, [expectedVersion, "\(expectedVersion) · Beta", "\(expectedVersion) · 베타"]) != nil
    }
    click(["Cancel", "취소"])
}
SWIFT
  run_bounded "native macOS UI driver compile" "${MAC_UI_BUILD_TIMEOUT:-600}" /usr/bin/xcrun swiftc "$swift_src" -o "$mac_ui_bin" || {
    result "FAILED: could not compile native macOS WKWebView Accessibility UI driver"
    return 1
  }
}

mac_ui_check() {
  local doc=$1 expected_version=$2 fixture=${3:-}
  build_mac_ui_driver || return $?
  # The driver's own waits add up to about 300 s (30 + 60 + 90 + 4 x 30); the
  # deadline also covers AX calls that block past those waits.
  run_bounded "native WKWebView UI check" "${MAC_UI_CHECK_TIMEOUT:-420}" \
    "$mac_ui_bin" check "$app_pid" "$(basename "$doc")" "$expected_version" || return $?
  if [ -n "${to_receipt:-}" ] || [ "${unmodified_mode:-false}" = true ]; then
    if [ -z "$fixture" ] || [ ! -f "$fixture" ]; then
      result "FAILED: missing candidate profile fixture ($fixture)"
      return 1
    fi
    if [ -z "${keychain_pw_file:-}" ] || [ ! -f "$keychain_pw_file" ]; then
      result "FAILED: missing candidate keychain password file"
      return 1
    fi
    run_bounded "G6 profile verify" "${G6_PROFILE_TIMEOUT:-120}" node "$here/g6-profile.mjs" verify --profile "$ud" --fixture "$fixture" \
      --macos-keychain-password-stdin --wait-storage-seconds 20 <"$keychain_pw_file" >/dev/null || return $?
  elif [ -n "$fixture" ] && [ -f "$fixture" ] && [ -n "${keychain_pw_file:-}" ] && [ -f "$keychain_pw_file" ]; then
    run_bounded "G6 profile verify" "${G6_PROFILE_TIMEOUT:-120}" node "$here/g6-profile.mjs" verify --profile "$ud" --fixture "$fixture" \
      --macos-keychain-password-stdin --wait-storage-seconds 20 <"$keychain_pw_file" >/dev/null || return $?
  fi
  return 0
}

mac_ui_update() {
  local current_version=$1 offered_version=$2
  build_mac_ui_driver || return $?
  # The driver's own waits add up to about 400 s (30 + 60 + 10 + 300).
  run_bounded "native WKWebView UI update" "${MAC_UI_UPDATE_TIMEOUT:-480}" \
    "$mac_ui_bin" update "$app_pid" "$current_version" "$offered_version" || return $?
}

# ---- a Tauri origin release (0.13.0 on), driven like the candidate ----
# The text of the mock document (probe.mjs make-docx): how the driver knows its editor
doc_text=넘어가기
# electron or tauri: the shell of the release installed in /Applications
origin_shell() {
  if [ -d "$app/Contents/Frameworks/Electron Framework.framework" ]; then echo electron; else echo tauri; fi
}
# $1 the document given at launch, open in its editor (start prompts answered)
mac_ui_open() {
  build_mac_ui_driver || return $?
  run_bounded "native WKWebView document open" "${MAC_UI_OPEN_TIMEOUT:-240}" \
    "$mac_ui_bin" open "$app_pid" "$doc_text" "$(basename "$1")" || return $?
}
# the origin's update offer taken over Home, Update Now ($1 installed, $2 offered)
mac_ui_offer() {
  build_mac_ui_driver || return $?
  run_bounded "native WKWebView update offer" "${MAC_UI_OPEN_TIMEOUT:-240}" \
    "$mac_ui_bin" offer "$app_pid" "$1" "$2" || return $?
}
mac_ui_close_tabs() {
  build_mac_ui_driver || return $?
  run_bounded "native WKWebView tab close" "${MAC_UI_OPEN_TIMEOUT:-240}" \
    "$mac_ui_bin" close-tabs "$app_pid" - - || return $?
}
# $1 typed into the open document's editor, key by key
mac_ui_type() {
  build_mac_ui_driver || return $?
  run_bounded "native WKWebView typing" "${MAC_UI_TYPE_TIMEOUT:-180}" \
    "$mac_ui_bin" type "$app_pid" "$doc_text" "$1" || return $?
}
# whether the open document's editor holds $1
mac_ui_editor() {
  build_mac_ui_driver || return $?
  run_bounded "native WKWebView editor read" "${MAC_UI_EDITOR_TIMEOUT:-120}" \
    "$mac_ui_bin" editor "$app_pid" "$doc_text" "$1" || return $?
}
# whether the profile's recent list (recent.json, a JSON array of paths) has the document
recent_has() {
  grep -qF -- "$(basename "$1")" "$ud/recent.json" 2>/dev/null
}

# The synthetic "seuoffice Safe Storage" item lives in a keychain of the run's
# own, first in the user search list, not in the runner's login keychain. An
# item `security` adds to the login keychain (version 512) carries the
# partition list "apple-tool:" whatever its ACL says (-A included), so every
# ad hoc signed app, whose partition is its own CDHash, gets the SecurityAgent
# password prompt (run 46552185257: an ad hoc reader is refused with -25293
# with UI off; runs 46357919847 and 46547640609: the candidate blocked on the
# prompt, missed its first quit request and failed the UI check). A keychain
# `security create-keychain` makes has no partition list, so the -A item opens
# for the candidate the way the app always looks it up (the user search list),
# and the run checks that before any candidate starts.
g6_keychain="$secrets_dir/g6-runner.keychain-db"
g6_keychain_pw_file="$secrets_dir/g6-runner-keychain.pw"
g6_keychain_created=false
g6_keychain_search=()
g6_keychain_reader=
make_g6_secret() {
  local file=$1 label=$2 old_umask gen_rc=0
  [ -s "$file" ] && return 0
  old_umask=$(umask)
  umask 077
  run_bounded "$label generation" "${OPENSSL_TIMEOUT:-60}" \
    openssl rand -base64 -out "$file" 16 || gen_rc=$?
  umask "$old_umask"
  if [ "$gen_rc" -ne 0 ] || [ ! -s "$file" ]; then
    rm -f "$file"
    result "FAILED: could not generate the $label"
    return 1
  fi
}
# The user search list as `security list-keychains` prints it: one quoted path a line
read_keychain_search() {
  local listed line
  listed=$(run_with_timeout 15 security list-keychains -d user </dev/null) || return 1
  g6_keychain_search=()
  while IFS= read -r line; do
    line=${line#"${line%%[![:space:]]*}"}
    line=${line#\"}
    line=${line%\"}
    [ -n "$line" ] && g6_keychain_search+=("$line")
  done <<<"$listed"
  return 0
}
ensure_g6_runner_keychain() {
  local kcpw rc=0
  make_g6_secret "$g6_keychain_pw_file" "runner keychain password" || return 1
  kcpw=$(cat "$g6_keychain_pw_file")
  if [ "$g6_keychain_created" != true ]; then
    read_keychain_search || { result "FAILED: could not read the keychain search list"; return 1; }
    # passwords go through `security -i` on stdin, never on argv
    printf 'create-keychain -p "%s" "%s"\n' "$kcpw" "$g6_keychain" \
      | run_with_timeout 15 security -i >/dev/null || rc=$?
    if [ "$rc" -ne 0 ] || path_absent "$g6_keychain"; then
      result "FAILED: could not create the runner keychain"
      return 1
    fi
    g6_keychain_created=true
    run_with_timeout 15 security list-keychains -d user -s "$g6_keychain" ${g6_keychain_search[@]+"${g6_keychain_search[@]}"} </dev/null || rc=$?
    # no lock timeout, no lock on sleep: a locked keychain prompts for its password
    run_with_timeout 15 security set-keychain-settings "$g6_keychain" </dev/null || rc=$?
    if [ "$rc" -ne 0 ]; then
      result "FAILED: could not put the runner keychain in the search list"
      return 1
    fi
  fi
  printf 'unlock-keychain -p "%s" "%s"\n' "$kcpw" "$g6_keychain" \
    | run_with_timeout 15 security -i >/dev/null || { result "FAILED: could not unlock the runner keychain"; return 1; }
}
# An ad hoc signed program (a CDHash of its own, as the candidate has) reads the
# item through the user search list with user interaction off: any prompt the
# candidate would get fails here instead (-25293 or -25308).
check_g6_keychain_item() {
  local src="$work_dir/g6-keychain-read.swift" rc=0
  if [ -z "$g6_keychain_reader" ] || [ ! -x "$g6_keychain_reader" ]; then
    mkdir -p "$work_dir"
    cat <<'SWIFT' >"$src" || { result "FAILED: could not write the keychain reader source"; return 1; }
import Foundation
import Security

SecKeychainSetUserInteractionAllowed(false)
let expected = String(decoding: FileHandle.standardInput.readDataToEndOfFile(), as: UTF8.self)
    .trimmingCharacters(in: .whitespacesAndNewlines)
let query: [String: Any] = [
    kSecClass as String: kSecClassGenericPassword,
    kSecAttrService as String: "seuoffice Safe Storage",
    kSecAttrAccount as String: "seuoffice Key",
    kSecReturnData as String: true,
]
func fail(_ why: String, _ code: Int32) -> Never { FileHandle.standardError.write(Data("keychain reader: \(why)\n".utf8)); exit(code) }
var data: CFTypeRef?
let status = SecItemCopyMatching(query as CFDictionary, &data)
guard status == errSecSuccess, let bytes = data as? Data else { fail("status \(status)", 1) }
guard String(decoding: bytes, as: UTF8.self) == expected else { fail("another password", 2) }
SWIFT
    g6_keychain_reader="$work_dir/g6-keychain-read"
    run_bounded "keychain reader build" "${SWIFT_BUILD_TIMEOUT:-300}" swiftc -O "$src" -o "$g6_keychain_reader" </dev/null >/dev/null || rc=$?
    [ "$rc" -ne 0 ] || run_with_timeout 30 codesign --force -s - "$g6_keychain_reader" </dev/null >/dev/null 2>&1 || rc=$?
    if [ "$rc" -ne 0 ]; then
      g6_keychain_reader=
      result "FAILED: could not build the ad hoc keychain reader"
      return 1
    fi
  fi
  run_with_timeout 15 "$g6_keychain_reader" <"$keychain_pw_file" || rc=$?
  if [ "$rc" -ne 0 ]; then
    result "FAILED: an ad hoc signed app cannot read the synthetic Safe Storage item without a prompt (reader exit $rc)"
    return 1
  fi
}
ensure_g6_keychain_pw() {
  ensure_secrets_dir
  make_g6_secret "$keychain_pw_file" "synthetic keychain password" || return 1
  ensure_g6_runner_keychain || return 1
  local pw del_rc count=0
  pw=$(cat "$keychain_pw_file")
  # every item of the name in the search list goes, so the lookup finds this one
  while [ "$count" -lt 20 ]; do
    del_rc=0
    run_with_timeout 15 security delete-generic-password -s "seuoffice Safe Storage" -a "seuoffice Key" >/dev/null 2>&1 </dev/null || del_rc=$?
    [ "$del_rc" -eq 0 ] || break
    count=$((count + 1))
  done
  if [ "$del_rc" -ne 44 ]; then
    result "FAILED: could not remove an earlier Safe Storage item (security exit $del_rc)"
    return 1
  fi
  # -A: any app may decrypt; the runner keychain adds no partition list
  printf 'add-generic-password -s "seuoffice Safe Storage" -a "seuoffice Key" -A -w "%s" "%s"\n' "$pw" "$g6_keychain" \
    | run_with_timeout 15 security -i >/dev/null
  check_g6_keychain_item
}
# Puts the user search list back and removes the runner keychain; called by the
# exit trap, so it must be safe to call twice.
cleanup_g6_keychain() {
  local rc=0 listed
  [ "$g6_keychain_created" = true ] || return 0
  if [ "${#g6_keychain_search[@]}" -gt 0 ]; then
    run_with_timeout 15 security list-keychains -d user -s "${g6_keychain_search[@]}" </dev/null >/dev/null 2>&1 || rc=$?
  fi
  run_with_timeout 15 security delete-keychain "$g6_keychain" </dev/null >/dev/null 2>&1 || rc=$?
  listed=$(run_with_timeout 15 security list-keychains -d user </dev/null 2>/dev/null) || rc=$?
  if [ "$rc" -ne 0 ] || grep -qF "$g6_keychain" <<<"$listed" || ! path_absent "$g6_keychain"; then
    cleanup_failed="${cleanup_failed:+${cleanup_failed}; }runner keychain still present or search list not restored"
    result "FAILED: runner keychain still present or search list not restored"
    return 1
  fi
  g6_keychain_created=false
}

make_feed() {
  local dir=$1 file=$2 version=$3 yml=${4:-}
  mkdir -p "$dir"
  node "$here/feed.mjs" make --file "$file" --version "$version" --out "$dir" ${yml:+--yml "$yml"} >/dev/null
}
# Copies the SeuOffice crash reports written since the run began into $out/crash.
# Never fails the run: a directory that is absent or unreadable is skipped.
collect_crash_reports() {
  local dir report copied=0 IFS=:
  for dir in $crash_report_dirs; do
    [ -d "$dir" ] && [ -r "$dir" ] || continue
    while IFS= read -r report; do
      [ -n "$report" ] || continue
      if mkdir -p "$out/crash" && cp -fp "$report" "$out/crash/" 2>/dev/null; then
        copied=$((copied + 1))
      fi
    done < <(find "$dir" -maxdepth 1 -type f -name 'SeuOffice*.ips' -newer "$crash_since" 2>/dev/null)
  done
  [ "$copied" -eq 0 ] || echo "== copied $copied SeuOffice crash report(s) to $out/crash"
  return 0
}
# The exit status of the app this script started ($2, default app_pid) once it has ended:
# every status goes to app-exit.tsv, and one that is not 0 also to result.txt (139 is
# SIGSEGV). A process that is still running, or that is not this shell's child (the app
# the swap relaunched), has no status here.
record_app_exit() {
  local label=$1 pid=${2:-${app_pid:-}} rc=0 what
  [ -n "$pid" ] || return 0
  ! kill -0 "$pid" 2>/dev/null || return 0
  wait "$pid" 2>/dev/null || rc=$?
  [ "$rc" -ne 127 ] || return 0
  append_line "$out/app-exit.tsv" "$label"$'\t'"$pid"$'\t'"$rc" || true
  [ "$rc" -ne 0 ] || return 0
  what="exit status $rc"
  if [ "$rc" -gt 128 ]; then
    what="$what, signal $((rc - 128))"
    [ "$rc" -ne 139 ] || what="$what (SIGSEGV)"
  fi
  result "the app (pid $pid) ended with $what ($label)" || true
}
# what ran, what listened, what the main process was doing and what was on screen
diagnose() {
  local d="$out/diag-$1"
  mkdir -p "$d"
  { ps -axo pid,ppid,etime,stat,command | grep -i '[S]euOffice'; lsof -nP -iTCP:$port -sTCP:LISTEN; } >"$d/ps.txt" 2>&1 || true
  curl -sS --max-time 5 "http://127.0.0.1:$port/json/list" >"$d/json-list.txt" 2>&1 || true
  for p in $(pgrep -f "$app/Contents/MacOS/SeuOffice"); do sample "$p" 3 -file "$d/sample-$p.txt" >/dev/null 2>&1 || true; done
  screencapture -x "$d/screen.png" 2>/dev/null || true
  ui_dump >"$d/ui.txt" 2>&1 || true
  ls -la "$ud" >"$d/userdata.txt" 2>&1 || true
  cp "$ud/update-log.txt" "$d/" 2>/dev/null || true
  collect_crash_reports
}

# ---- quitting ----
quit_target=
# The request to quit. osascript's own error (the app already gone, a quit the
# app called off) is left to settle_quit, which judges the quit by whether the
# process ends; a missed deadline (124) or a process of its group that survived
# (125) is recorded by run_bounded and returned unchanged.
ask_quit() {
  local rc=0
  run_bounded "quit request" 10 osascript \
    -e 'with timeout of 5 seconds' \
    -e "tell application id \"$bundle_id\" to quit" \
    -e 'end timeout' 2>/dev/null </dev/null || rc=$?
  case "$rc" in 124|125) return "$rc" ;; esac
  return 0
}
# pgrep exits 1 only when it found no process; any other failure leaves the
# app's end unproven.
quit_done() {
  local rc=0
  if [ -n "$quit_target" ]; then
    ! kill -0 "$quit_target" 2>/dev/null
  else
    pgrep -f "$app/Contents/MacOS/SeuOffice" >/dev/null 2>&1 || rc=$?
    [ "$rc" -eq 1 ]
  fi
}
wait_until() {
  local seconds=$1; shift
  for _ in $(seq "$seconds"); do "$@" && return 0; sleep 1; done
  return 1
}
quit_failed=
# The quit of the running app, judged by quit-policy.mjs: $1 names it, $2 is the version
# that quits, $3 is "ask" (the request is sent here) or "asked" (it was sent already, by the
# app itself: Restart & Install), $4 the process to wait for (default: the app's processes,
# which is wrong after an update, when the swap starts the new app at once).
settle_quit() {
  local label=$1 quitting=$2 how=$3 first=no second_sent=no second=no rc=0 verdict note reason
  quit_target=${4:-}
  if [ "$how" = ask ]; then ask_quit || return $?; fi
  if wait_until "$first_window" quit_done; then first=yes; fi
  record_app_exit "$label" "${quit_target:-}"
  verdict=$(node "$here/quit-policy.mjs" "$quitting" "$first") || rc=$?
  if [ "$rc" = 10 ]; then
    ask_quit || return $?
    second_sent=yes
    if wait_until "$first_window" quit_done; then second=yes; fi
    rc=0
    verdict=$(node "$here/quit-policy.mjs" "$quitting" no yes "$second") || rc=$?
  fi
  if [ "$rc" = 0 ]; then
    note=$(node -p 'JSON.parse(process.argv[1]).note ?? ""' "$verdict")
    if [ -n "$note" ]; then
      append_line "$out/notes.tsv" "$label"$'\t'"$quitting"$'\t'"$note" || return $?
      result "$note" || return $?
      result "  (the quit of $quitting, $label)" || return $?
    fi
    return 0
  fi
  reason=$(node -p 'JSON.parse(process.argv[1]).reason ?? "the quit policy said no"' "$verdict" 2>/dev/null || echo "the quit policy could not be read")
  diagnose "quit-$label"
  quit_failed="the app did not quit as asked ($label): $reason"
  result "FAILED: $quit_failed"
  pkill -9 -f "$app/Contents/MacOS/SeuOffice" || true
  quit_target=
}
stop_app() {
  local rc=0
  pgrep -f "$app/Contents/MacOS/SeuOffice" >/dev/null 2>&1 || rc=$?
  if [ "$rc" -eq 1 ]; then return 0; fi
  if [ "$rc" -ne 0 ]; then
    quit_failed="cannot tell whether SeuOffice is running (${1:-stop}, pgrep exit $rc)"
    result "FAILED: $quit_failed"
    return "$rc"
  fi
  settle_quit "${1:-stop}" "$(version)" ask
}
# The swap relaunches the updated bundle without --use-mock-keychain, so an
# ad-hoc signed bundle creates a "seuoffice Safe Storage" item bound to its own
# CDHash. When a later hop launches another ad-hoc bundle (different CDHash),
# macOS blocks its main thread on a SecurityAgent password prompt and the first
# quit request times out (run 46232947918). Clearing these ad-hoc items between
# hops keeps the runner keychain clean while --use-mock-keychain still verifies
# the sealed AI key across every update in probe seed/check.
adhoc_keychain_cleared=false
clear_adhoc_keychain_items() {
  local service count rc verify_rc failed=false
  for service in "seuoffice Safe Storage" "SeuOffice Safe Storage"; do
    count=0
    while [ "$count" -lt 20 ]; do
      rc=0
      if declare -F run_with_timeout >/dev/null 2>&1; then
        run_with_timeout 10 security delete-generic-password -s "$service" >/dev/null 2>&1 </dev/null || rc=$?
      else
        security delete-generic-password -s "$service" >/dev/null 2>&1 </dev/null || rc=$?
      fi
      if [ "$rc" -eq 0 ]; then
        count=$((count + 1))
        continue
      fi
      if [ "$rc" -eq 44 ]; then
        break
      fi
      failed=true
      break
    done
    verify_rc=0
    if declare -F run_with_timeout >/dev/null 2>&1; then
      run_with_timeout 10 security find-generic-password -s "$service" >/dev/null 2>&1 </dev/null || verify_rc=$?
    else
      security find-generic-password -s "$service" >/dev/null 2>&1 </dev/null || verify_rc=$?
    fi
    if [ "$verify_rc" -ne 44 ]; then
      failed=true
    fi
  done
  if [ "$failed" = true ]; then
    cleanup_failed="${cleanup_failed:+${cleanup_failed}; }synthetic keychain item still present or deletion failed"
    if declare -F result >/dev/null 2>&1; then
      result "FAILED: synthetic keychain cleanup failed or item still present"
    fi
    return 1
  fi
  adhoc_keychain_cleared=true
  return 0
}
# the last resort of the exit trap: nothing may outlive the run. pgrep exits 1
# only when it found no process; any other status (a match, or pgrep failing)
# leaves the absence unproven, and a process still there after the kill is a
# cleanup failure.
force_stop() {
  local rc=0 i
  pgrep -f "$app/Contents/MacOS/SeuOffice" >/dev/null 2>&1 || rc=$?
  if [ "$rc" -ne 1 ]; then
    ask_quit
    wait_until 10 quit_done || true
    pkill -9 -f "$app/Contents/MacOS/SeuOffice" || true
    for i in 1 2 3 4 5 6 7 8 9 10; do
      rc=0
      pgrep -f "$app/Contents/MacOS/SeuOffice" >/dev/null 2>&1 || rc=$?
      [ "$rc" -ne 1 ] || break
      sleep 0.2
    done
    if [ "$rc" -ne 1 ]; then
      cleanup_failed="${cleanup_failed:+${cleanup_failed}; }SeuOffice processes still running or not verifiable at exit"
      result "FAILED: SeuOffice processes still running or not verifiable at exit"
    fi
  fi
  clear_adhoc_keychain_items
}
version() { /usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist"; }
# The receipt of a passing run. Written beside its place and renamed into it,
# so a partial write is never a receipt; a failed write leaves no temporary file.
write_receipt() {
  node - "$out/result.json" "$from" "$to_version" "$next_version" "$channel" "$to_receipt" "$next_receipt" "$out/notes.tsv" "$adhoc_keychain_cleared" "$out/to-yml-evidence.json" "$out/next-yml-evidence.json" "$feed_rewritten" "$resigned" <<'NODE'
  const fs = require('node:fs')
  const [output, from, to, next, channel, toPath, nextPath, notesPath, adhocCleared, toYmlEvPath, nextYmlEvPath, feedRewrittenArg, resignedArg] = process.argv.slice(2)
  const readJson = (file) => (file && fs.existsSync(file)) ? JSON.parse(fs.readFileSync(file, 'utf8')) : null
  const notes = fs.readFileSync(notesPath, 'utf8').split('\n').filter(Boolean)
    .map((line) => { const [label, version, note] = line.split('\t'); return { label, version, note } })
  const feedRewritten = feedRewrittenArg === 'true'
  const resigned = resignedArg === 'true'
  const toYmlEvidence = readJson(toYmlEvPath)
  const nextYmlEvidence = readJson(nextYmlEvPath)
  const originalChannelYmlUsed = Boolean(toYmlEvidence?.verified) && (!next || Boolean(nextYmlEvidence?.verified))
  const unmodifiedCandidate = !feedRewritten && !resigned && originalChannelYmlUsed
  const channelYmlEvidence = {
    ...(toYmlEvidence ? { to: toYmlEvidence } : {}),
    ...(nextYmlEvidence ? { next: nextYmlEvidence } : {}),
  }
  const body = JSON.stringify({
    from, to, next, channel, passed: true,
    feedRewritten,
    resigned,
    originalChannelYmlUsed,
    channelYmlEvidence,
    unmodifiedCandidate,
    toReceipt: readJson(toPath), nextReceipt: readJson(nextPath),
    checks: [
      'profile-initially-absent', 'seeded', 'candidate-ui-data',
      ...(next ? ['second-update-ui-data'] : []),
      'clean-document-update', 'unsaved-document-prompt', 'unsaved-text-kept',
    ],
    exclusions: ['real-macos-keychain-continuity'],
    keychainContinuity: {
      verified: false,
      mode: 'ad-hoc-mock-only',
      excludedFromRealKeychainEvidence: true,
      adhocKeychainCleared: adhocCleared === 'true',
      reason: 'ad-hoc/mock only; Developer ID signed build required for real macOS keychain continuity verification',
    },
    notes,
  }, null, 2) + '\n'
  try {
    fs.writeFileSync(`${output}.tmp`, body)
    fs.renameSync(`${output}.tmp`, output)
  } catch (error) {
    try { fs.rmSync(`${output}.tmp`, { force: true }) } catch {}
    process.stderr.write(`Cannot write the receipt ${output}: ${error.message}\n`)
    process.exit(1)
  }
NODE
}
# The run's final status, the last step of the exit trap. A run passes only when
# it reached its end (run_passed), every cleanup, deadline and write held, the default
# profile and every WebKit store are removed and proven absent, and the summary
# and the receipt were written. Nothing but the "passed" line follows the
# receipt, and any failing exit removes it.
finish_exit() {
  local rc=$1
  if [ "$rc" -eq 0 ] && [ "${run_passed:-false}" != true ]; then
    rc=1
  fi
  if [ "$rc" -eq 0 ]; then
    remove_paths_verified "default profile and WebView store" "${default_ud:-}" "${default_webkit:-}" || rc=1
  fi
  if [ "$rc" -eq 0 ] && { [ -n "${quit_failed:-}" ] || [ -n "${cleanup_failed:-}" ] || [ -n "${timeout_failed:-}" ] || [ -n "${write_failed:-}" ]; }; then
    rc=1
  fi
  if [ "$rc" -eq 0 ]; then
    if ! { result "keychain-continuity: EXCLUDED (ad-hoc/mock only; Developer ID signed build required for real keychain verification)" &&
      write_receipt && result passed && [ -z "${write_failed:-}" ]; }; then
      rc=1
      result "FAILED: could not write the summary or the receipt" 2>/dev/null || true
    fi
  fi
  if [ "$rc" -ne 0 ]; then
    rm -f -- "$out/result.json" "$out/result.json.tmp" 2>/dev/null || true
    if ! path_absent "$out/result.json" || ! path_absent "$out/result.json.tmp"; then
      echo "Cannot remove the receipt of a failed run: $out/result.json" >&2
    fi
  fi
  exit "$rc"
}
trap 'exit_rc=$?; set +e; stop_feed_server; force_stop; record_app_exit exit; sleep "${CRASH_REPORT_SETTLE:-5}"; collect_crash_reports; cleanup_g6_keychain; cleanup_proxy_tls; cleanup_secrets; cleanup_work; finish_exit "$exit_rc"' EXIT

# ---- the question about unsaved changes (a native sheet), through System Events ----
# the buttons of the sheet, "|" between: or no-sheet / no-process; fails with the system's answer
ui_buttons() {
  run_bounded "System Events sheet query" 35 osascript <<'APPLESCRIPT' 2>&1
with timeout of 30 seconds
  tell application "System Events"
    if not (exists process "SeuOffice") then return "no-process"
    tell process "SeuOffice"
      repeat with w in windows
        if (count of sheets of w) > 0 then
          set names to {}
          repeat with b in (buttons of sheet 1 of w)
            set end of names to name of b
          end repeat
          set AppleScript's text item delimiters to "|"
          return names as text
        end if
      end repeat
    end tell
  end tell
  return "no-sheet"
end timeout
APPLESCRIPT
}
ui_click() {
  run_bounded "System Events sheet answer" 35 osascript - "$1" <<'APPLESCRIPT' 2>&1
on run argv
  set wanted to item 1 of argv
  with timeout of 30 seconds
    tell application "System Events"
      tell process "SeuOffice"
        repeat with w in windows
          if (count of sheets of w) > 0 then
            click button wanted of sheet 1 of w
            return "clicked " & wanted
          end if
        end repeat
      end tell
    end tell
    return "no-sheet"
  end timeout
end run
APPLESCRIPT
}
ui_dump() {
  run_with_timeout 35 osascript -e 'with timeout of 30 seconds' -e 'tell application "System Events" to tell process "SeuOffice" to return entire contents of window 1' -e 'end timeout' 2>&1 </dev/null
}
prompt_up() { ui_buttons >"$out/ui-buttons.txt" 2>&1 && grep -q 'Save' "$out/ui-buttons.txt" && grep -q 'Cancel' "$out/ui-buttons.txt"; }
# in this shell, not a command substitution, so a failure ui_buttons records is kept
prompt_gone() { ui_buttons >"$out/ui-buttons.txt" 2>&1 && [ "$(cat "$out/ui-buttons.txt")" = no-sheet ]; }
doc_has() { unzip -p "$1" word/document.xml 2>/dev/null | grep -qF -- "$2"; }
app_alive() { kill -0 "$app_pid" 2>/dev/null; }
# the update log may hold an earlier run's lines (it is not under the profile this run chose):
# only what was written since update_log_mark counts
update_log_mark=0
# Read whole, not piped into grep -q: grep stops at the first match, tail then
# dies of SIGPIPE, and pipefail under `!` turned a begun install into none. No
# log yet means nothing began; a log that cannot be read proves nothing.
no_install_began() {
  local log_file="$ud/update-log.txt" lines rc=0
  lines=$(tail -n "+$((update_log_mark + 1))" "$log_file" 2>/dev/null) || rc=$?
  if [ "$rc" -ne 0 ]; then
    path_absent "$log_file"
    return
  fi
  case "$lines" in *"phase will-quit"*) return 1 ;; esac
  return 0
}

unsaved_fail() {
  diagnose "unsaved-$1"
  result "FAILED: unsaved document: $2"
  exit 1
}
# The origin's own controls: CDP into an Electron origin, native UI for a Tauri one
origin_dirty() {
  if [ "$origin" = tauri ]; then mac_ui_type "$1"; else probe dirty --marker "$1"; fi
}
origin_editor() {
  if [ "$origin" = tauri ]; then mac_ui_editor "$1"; else probe editor --marker "$1"; fi
}
# $1 the installed version, which the update card shows beside the offered one
origin_update() {
  if [ "$origin" = tauri ]; then mac_ui_update "$1" "$to_version"; else probe update --version "$to_version"; fi
}
# the shell's session record no longer lists the document, so its next start
# does not reopen it (g6-profile.mjs session-drops)
session_drops() { node "$here/g6-profile.mjs" session-drops --profile "$ud" --doc "$1" 2>"$out/session-drops.txt"; }
# what the app does with a document that has unsaved changes when Restart & Install quits it
# $1 the document, $2 the text typed into it, $3 the installed version
# Tauri releases whose macOS app offers the update only once in a run that
# opened a document. In the shipped 0.13.0, opening a document releases the
# main window's Home view ("Renderer document is no longer available"), and
# the update window, parented to the main window, can then no longer be made
# ("the update window did not open: no parent window 1"); the card closes at
# Restart & Install, so after Cancel nothing offers the update again in that
# run (G6 runs 47156524773, 47166278433 and 47169629755). Listed by version so
# that a release without the defect keeps the single-run check.
origin_offers_once() { case "$1" in 0.13.0) return 0 ;; *) return 1 ;; esac; }
# For such an origin: after the Cancel round the app is quit without saving,
# as a person does, and started again; the offer is taken on Home, the
# document opened and typed into again, and the Save round runs on that.
origin_reopen_dirty() {
  local doc=$1 marker=$2 installed=$3 before=$4 quitting=$app_pid rc=0
  quit_target=$quitting
  ask_quit || unsaved_fail reopen-quit "the app could not be asked to quit"
  wait_until 60 prompt_up || unsaved_fail reopen-prompt "the quit did not ask about the unsaved changes"
  ui_click "Don't Save" >"$out/ui-click.txt" 2>&1 || unsaved_fail reopen-dont-save "the question could not be answered: $(cat "$out/ui-click.txt")"
  wait_until 60 quit_done || unsaved_fail reopen-quit "the app did not quit after Don't Save"
  quit_target=
  # a quit a person asked for ends with status 0: a crash or a kill is not one
  wait "$quitting" 2>/dev/null || rc=$?
  append_line "$out/app-exit.tsv" "reopen-quit"$'\t'"$quitting"$'\t'"$rc" || true
  [ "$rc" -eq 0 ] || unsaved_fail reopen-exit "the app ended with exit status $rc after Don't Save"
  [ "$(shasum -a 256 "$doc" | cut -d' ' -f1)" = "$before" ] || unsaved_fail reopen-file "Don't Save changed the document file"
  start_candidate_app
  mac_ui_offer "$installed" "$to_version" || unsaved_fail reopen-offer "the $installed app did not offer $to_version over Home again"
  open -a "$app" "$doc"
  mac_ui_open "$doc" || unsaved_fail reopen-open "the document did not open again"
  origin_dirty "$marker" || unsaved_fail reopen-dirty "the text could not be typed into the document again"
  result "[unsaved] quit without saving, started again, took the offer on Home and typed $marker again"
}
unsaved_prompt() {
  local doc=$1 marker=$2 installed=$3 before
  before=$(shasum -a 256 "$doc" | cut -d' ' -f1)
  update_log_mark=$(wc -l <"$ud/update-log.txt" 2>/dev/null || echo 0)
  origin_dirty "$marker" || unsaved_fail dirty "the text could not be typed into the open document"
  result "[unsaved] typed $marker into the open document"
  for round in cancel save; do
    origin_update "$installed" || unsaved_fail "$round-update" "Restart & Install could not be pressed"
    if ! wait_until 60 prompt_up; then
      unsaved_fail "$round-prompt" "no question about unsaved changes within 60 s of Restart & Install (sheet: $(cat "$out/ui-buttons.txt" 2>/dev/null))"
    fi
    result "[unsaved] the app asked: $(cat "$out/ui-buttons.txt")"
    sleep 10
    app_alive || unsaved_fail "$round-quit" "the app quit with unsaved changes while the question was open"
    no_install_began || unsaved_fail "$round-install" "the update began to install while the question was open"
    [ "$(shasum -a 256 "$doc" | cut -d' ' -f1)" = "$before" ] || unsaved_fail "$round-file" "the document file changed before the question was answered"
    origin_editor "$marker" >/dev/null || unsaved_fail "$round-text" "the typed text is gone from the editor while the question is open"
    screencapture -x "$out/unsaved-$round-prompt.png" 2>/dev/null || true
    if [ "$round" = cancel ]; then
      ui_click Cancel >"$out/ui-click.txt" 2>&1 || unsaved_fail cancel-click "the sheet could not be answered: $(cat "$out/ui-click.txt")"
      wait_until 20 prompt_gone || unsaved_fail cancel-gone "the question stayed after Cancel"
      sleep 5
      app_alive || unsaved_fail cancel-quit "the app quit after Cancel"
      origin_editor "$marker" >/dev/null || unsaved_fail cancel-text "the typed text is gone after Cancel"
      no_install_began || unsaved_fail cancel-install "the update began to install after Cancel"
      result "[unsaved] Cancel kept the app, the question closed, the text stayed in the editor"
      if [ "$origin" = tauri ] && origin_offers_once "$installed"; then origin_reopen_dirty "$doc" "$marker" "$installed" "$before"; fi
    fi
  done
  ui_click Save >"$out/ui-click.txt" 2>&1 || unsaved_fail save-click "the sheet could not be answered: $(cat "$out/ui-click.txt")"
  wait_until 60 doc_has "$doc" "$marker" || unsaved_fail save-file "the document file does not hold the typed text 60 s after Save"
  result "[unsaved] Save wrote the typed text into the document file"
}

# ---- one update from the installed release to TO ----
channel=${CHANNEL:-latest}
case "$channel" in
  latest|stable) ;;
  *) echo "unknown channel: $channel" >&2; exit 1 ;;
esac
unmodified_mode=${UNMODIFIED_CANDIDATE:-false}
feed_rewritten=false
resigned=false
if [ "$unmodified_mode" = true ]; then
  [ -n "${TO_YML:-}" ] && { [ -z "$next_zip" ] || [ -n "${NEXT_YML:-}" ]; } || { echo "UNMODIFIED_CANDIDATE=true requires original TO_YML and NEXT_YML" >&2; exit 1; }
fi
install_from() {
  clear_adhoc_keychain_items
  remove_paths_verified "previous install and WebView store" "$app" "$(dirname "$app")/.SeuOffice.app.update" \
    "$(dirname "$app")/.SeuOffice.app.previous" "$default_webkit" || exit 1
  ditto -x -k "$from_zip" /Applications
  if [ "$unmodified_mode" != true ]; then
    feed_rewritten=true
    resigned=true
    node "$here/feed.mjs" point --resources "$app/Contents/Resources" --url http://127.0.0.1:8765/ >/dev/null
    codesign --force --deep -s - "$app"
  fi
}
wait_docs_page() { wait_until 60 bash -c "curl -fsS --max-time 5 http://127.0.0.1:$port/json/list 2>/dev/null | grep -q 'docs/index.html'"; }
# $1 clean or unsaved, $2 the profile folder of the run
update_path() {
  local mode=$1 doc="$out/migration-test-$1.docx" seed="$out/seed-$1.json" ls_file="$out/g6-ls-$1.json" fixture="$out/g6-fixture-$1.json" marker from_version origin
  ud=$2
  if [ "$ud" = "$default_ud" ]; then
    unset SEUOFFICE_USER_DATA
  else
    export SEUOFFICE_USER_DATA="$ud"
  fi
  install_from
  from_version=$(version)
  origin=$(origin_shell)
  result "[$mode] installed $from_version ($channel, $origin)"
  node "$here/probe.mjs" make-docx "$doc"
  if [ "$origin" = tauri ]; then
    # A Tauri release has no DevTools port: the document is opened through its
    # own UI, and the data goes into the profile while it is not running. Its
    # AI key is sealed with the runner keychain's Safe Storage password, which
    # the app reads as the candidate does.
    ensure_g6_keychain_pw
    start_candidate_app "$doc"
    if ! mac_ui_open "$doc" || ! wait_until 30 recent_has "$doc"; then
      diagnose "$mode-origin-open"
      result "FAILED: [$mode] the $from_version app did not open the document into its recent list"
      exit 1
    fi
    # Its tab is closed before it stops: 0.13.0 restoring a session with the
    # document in it opens no update card ("no parent window 1", G6 runs
    # 47141940504 and 47146292569). The document is opened again from Home.
    mac_ui_close_tabs || { diagnose "$mode-origin-close"; result "FAILED: [$mode] the document's tab could not be closed"; exit 1; }
    if ! wait_until 30 session_drops "$doc"; then
      diagnose "$mode-origin-session"
      result "FAILED: [$mode] the $from_version app would reopen the document at its next start: $(cat "$out/session-drops.txt" 2>/dev/null)"
      exit 1
    fi
    stop_app "$mode-opened"
    run_bounded "G6 localStorage seed" "${G6_PROFILE_TIMEOUT:-120}" node "$here/g6-profile.mjs" seed-native-ls --profile "$ud" --out "$ls_file" >/dev/null
    ensure_g6_keychain_pw
    run_bounded "G6 profile seed" "${G6_PROFILE_TIMEOUT:-120}" node "$here/g6-profile.mjs" seed --profile "$ud" --project "$work_dir/g6-project-$mode" \
      --doc "$doc" --ls-file "$ls_file" --out "$fixture" \
      --macos-keychain-password-stdin <"$keychain_pw_file" >/dev/null
  else
    start_app "$doc"
    sleep 10
    probe seed --out "$seed"
    if [ -n "$to_receipt" ] || [ "$unmodified_mode" = true ]; then
      run_bounded "G6 localStorage seed" "${G6_PROFILE_TIMEOUT:-120}" node "$here/g6-profile.mjs" seed-ls --port "$port" --out "$ls_file" >/dev/null
    fi
    stop_app "$mode-seeded"
    if [ -n "$to_receipt" ] || [ "$unmodified_mode" = true ]; then
      ensure_g6_keychain_pw
      run_bounded "G6 profile seed" "${G6_PROFILE_TIMEOUT:-120}" node "$here/g6-profile.mjs" seed --profile "$ud" --project "$work_dir/g6-project-$mode" \
        --doc "$doc" --ls-file "$ls_file" --out "$fixture" \
        --macos-keychain-password-stdin <"$keychain_pw_file" >/dev/null
    fi
  fi
  result "[$mode] seeded"

  # the document open again, the way a person has it when the update comes.
  # The undecided recovery copy seeded above makes the old app ask about it
  # first ("Documents with unsaved content") and hold the document until the
  # list is answered; a person answers "Decide later" (launch-list.mjs, or
  # the native UI driver for a Tauri origin).
  if [ "$origin" = tauri ]; then
    # Started as a person starts it, without the document, which is opened
    # once the update is offered over Home: given the path at start, 0.13.0
    # opens no update card (G6 run 47141940504).
    start_candidate_app
    # This start applies the seeded marker to the origin's own store; the
    # import cache then gets a stand-in, so the marker lives only in that
    # store and a candidate that resets it fails the check
    if ! run_bounded "G6 localStorage release" "${G6_PROFILE_TIMEOUT:-120}" node "$here/g6-profile.mjs" release-native-ls --profile "$ud" \
      --ls-file "$ls_file" --wait-storage-seconds 60 >/dev/null; then
      diagnose "$mode-origin-release"
      result "FAILED: [$mode] the $from_version app did not put the seeded localStorage marker into its own store"
      exit 1
    fi
    mac_ui_offer "$from_version" "$to_version" || { diagnose "$mode-origin-offer"; result "FAILED: [$mode] the $from_version app did not offer $to_version over Home"; exit 1; }
    # handed to the running app as Finder hands it a document: Home's Recent
    # row pressed through Accessibility only selected it (G6 run 47162724170)
    open -a "$app" "$doc"
    mac_ui_open "$doc" || { diagnose "$mode-no-docs-page"; result "FAILED: [$mode] the document did not open"; exit 1; }
  else
    start_app "$doc"
    if ! run_bounded "old app launch list" "${LAUNCH_LIST_TIMEOUT:-120}" \
      node "$here/probe.mjs" launch-list --port "$port" --timeout 90 >"$out/launch-list-$mode.json"; then
      diagnose "$mode-launch-list"
      result "FAILED: [$mode] the old app's crash-recovery launch list was not answered: $(cat "$out/launch-list-$mode.json" 2>/dev/null)"
      exit 1
    fi
    result "[$mode] old app launch list: $(cat "$out/launch-list-$mode.json")"
    wait_docs_page || { diagnose "$mode-no-docs-page"; result "FAILED: [$mode] the document did not open"; exit 1; }
  fi
  sleep 5
  if [ "$mode" = unsaved ]; then
    marker="MIGRATIONDIRTY$(date +%s)"
    unsaved_prompt "$doc" "$marker" "$from_version"
  else
    origin_update "$from_version" || { diagnose "$mode-update"; result "FAILED: [$mode] the $from_version app did not offer and install $to_version"; exit 1; }
  fi
  verify_channel_yml "$out/feed.log" "${TO_YML:-}" "$to_version" "$out/to-yml-evidence.json"
  settle_quit "$mode-restart-install" "$from_version" asked "$app_pid"
  for _ in $(seq 180); do [ "$(version)" = "$to_version" ] && break; sleep 1; done
  # the swap relaunches the app after the new bundle is in place: wait for it,
  # or a later start hands over to it (single instance) and quits
  for _ in $(seq 60); do pgrep -f "$app/Contents/MacOS/SeuOffice" >/dev/null && break; sleep 1; done
  sleep 10
  stop_app "$mode-updated"
  clear_adhoc_keychain_items
  [ "$(version)" = "$to_version" ] || { result "[$mode] still $(version) after the update"; exit 1; }
  result "[$mode] updated to $to_version"

  if [ -n "$to_receipt" ] || [ "$unmodified_mode" = true ]; then
    ensure_g6_keychain_pw
  fi
  start_candidate_app
  sleep 10
  if ! mac_ui_check "$doc" "$to_version" "$fixture"; then
    diagnose "$mode-first-check"
    result "FAILED: [$mode] first candidate native WKWebView UI/profile check"
    exit 1
  fi
  stop_app "$mode-checked"
  result "[$mode] checked $to_version"
  # the document the update found open: still in its file, with what was typed
  doc_has "$doc" '넘어가기' || { result "FAILED: [$mode] the document lost its original text"; exit 1; }
  if [ "$mode" = unsaved ]; then
    doc_has "$doc" "$marker" || { result "FAILED: [$mode] the document lost the typed text"; exit 1; }
  fi
  result "[$mode] the document that was open keeps its text"
}

if [ "$channel" = stable ]; then
  from_pattern='SeuOffice-*-arm64-mac-stable.zip'
else
  from_pattern='SeuOffice-*-arm64-mac.zip'
fi
gh release download "$from" --repo seuput-inc/seuoffice --dir "$work_dir/from" --pattern "$from_pattern" --clobber
if [ "$channel" = stable ]; then
  from_zip=$(find "$work_dir/from" -maxdepth 1 -type f -name 'SeuOffice-*-arm64-mac-stable.zip' | sort | head -1)
else
  from_zip=$(find "$work_dir/from" -maxdepth 1 -type f -name 'SeuOffice-*-arm64-mac.zip' ! -name '*-stable.zip' | sort | head -1)
fi
[ -n "$from_zip" ] && [ -f "$from_zip" ] || { result "FAILED: no macOS archive for channel $channel in release $from"; exit 1; }

make_feed "$work_dir/feed" "$to_zip" "$to_version" "${TO_YML:-}"
start_feed_server "$work_dir/feed" "$to_version" "$out/feed.log"

update_path clean "$default_ud"
remove_paths_verified "default profile and WebView store" "$default_ud" "$default_webkit" || exit 1
assert_default_paths_absent
update_path unsaved "$default_ud"
result "checked $to_version"

if [ -n "$next_zip" ]; then
make_feed "$work_dir/feed-next" "$next_zip" "$next_version" "${NEXT_YML:-}"
start_feed_server "$work_dir/feed-next" "$next_version" "$out/feed-next.log" "$to_version" "$work_dir/feed"
if [ "$unmodified_mode" != true ]; then
  feed_rewritten=true
  resigned=true
  node "$here/feed.mjs" point --resources "$app/Contents/Resources" --url http://127.0.0.1:8765/ >/dev/null
  codesign --force --deep -s - "$app"
fi
if [ -n "$to_receipt" ] || [ "$unmodified_mode" = true ]; then
  ensure_g6_keychain_pw
fi
start_candidate_app
if ! mac_ui_update "$to_version" "$next_version"; then
  diagnose second-update
  result "FAILED: second update via native macOS WKWebView UI control"
  exit 1
fi
verify_channel_yml "$out/feed-next.log" "${NEXT_YML:-}" "$next_version" "$out/next-yml-evidence.json"
settle_quit second-restart-install "$to_version" asked "$app_pid"
for _ in $(seq 180); do [ "$(version)" = "$next_version" ] && break; sleep 1; done
for _ in $(seq 60); do pgrep -f "$app/Contents/MacOS/SeuOffice" >/dev/null && break; sleep 1; done
sleep 10
stop_app second-updated
clear_adhoc_keychain_items
[ "$(version)" = "$next_version" ] || { result "still $(version) after the second update"; exit 1; }
if [ -n "$to_receipt" ] || [ "$unmodified_mode" = true ]; then
  ensure_g6_keychain_pw
fi
start_candidate_app
sleep 10
if ! mac_ui_check "$out/migration-test-unsaved.docx" "$next_version" "$out/g6-fixture-unsaved.json"; then
  diagnose second-check
  result "FAILED: second candidate native WKWebView UI/profile check"
  exit 1
fi
stop_app second-checked
result "second update checked $next_version"
fi
stop_feed_server
clear_adhoc_keychain_items || exit 1
cleanup_g6_keychain || exit 1
cleanup_proxy_tls || exit 1
cleanup_secrets || exit 1
cleanup_work || exit 1
[ -z "$quit_failed" ] && [ -z "${cleanup_failed:-}" ] && [ -z "${timeout_failed:-}" ] && [ -z "${write_failed:-}" ] || exit 1
# The receipt is written by the exit trap (finish_exit) after its own cleanup.
run_passed=true
