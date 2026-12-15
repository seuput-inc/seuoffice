/**
 * A second look at a failed central process comparison (tools/main-diff), for differences
 * that come and go between runs.
 *
 *   node scripts/ci/main-diff-rerun.mjs --log <gate.txt> [--times 2] -- <gate command ...>
 *
 * The comparison failed. When the only reason is differences of functions (no stale ledger
 * entry, no function under its floor, no group that did not finish), those functions alone run
 * again, `--times` times, each with `--fn` for every one of them and its report in
 * `<log dir>/rerun-<n>`. All reruns equal: the difference did not reproduce, the step passes
 * with a warning that names the functions, and the summary says so. A rerun that differs, or any
 * other reason, fails as before.
 *
 * Known case (2026-12-14): `subscription/status.detectSubscriptionLogins` case 2 starts two
 * detections at once in the TypeScript oracle; they settle in the order their I/O ends, so the
 * clear order of their two timers in the logs alternates between runs. Rust clears in a fixed
 * order. The cause is the oracle's side of the case; this keeps it from failing a run until the
 * case compares the timers as a set.
 */
import { spawnSync } from 'node:child_process'
import { appendFileSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { pathToFileURL } from 'node:url'

const FUNCTION = /^(\S+): \d+ checks, (\d+) differences, \d+ listed, \d+ distinct(.*)$/

/**
 * The functions that differed, when nothing else failed the comparison; else why not.
 * @returns {{ fns: string[] } | { reason: string }}
 */
export function differingOnly(log) {
  const lines = log.split('\n').map((line) => line.replace(/^\S+Z /, '').trimEnd())
  if (lines.some((line) => line.startsWith('STALE ledger entry')))
    return { reason: 'a stale ledger entry' }
  if (lines.some((line) => /^GROUP \S+ did not finish/.test(line)))
    return { reason: 'a group that did not finish' }
  if (lines.some((line) => line.startsWith('no such group'))) return { reason: 'no such group' }
  const fns = []
  for (const line of lines) {
    const m = FUNCTION.exec(line)
    if (!m) continue
    if (m[3].includes('FLOOR')) return { reason: `${m[1]} is under its floor` }
    if (Number(m[2]) > 0) fns.push(m[1])
  }
  if (!lines.some((line) => /^\d+ checks, \d+ equal, \d+ differences, /.test(line)))
    return { reason: 'the comparison wrote no total' }
  if (fns.length === 0) return { reason: 'no function differed' }
  return { fns: [...new Set(fns)] }
}

function main(argv) {
  const split = argv.indexOf('--')
  const options = split < 0 ? argv : argv.slice(0, split)
  const command = split < 0 ? [] : argv.slice(split + 1)
  const option = (name) => {
    const at = options.indexOf(name)
    return at >= 0 ? options[at + 1] : undefined
  }
  const logPath = option('--log')
  const times = Number(option('--times') ?? 2)
  if (!logPath || command.length === 0 || !(times >= 1)) {
    console.error('usage: main-diff-rerun.mjs --log <gate.txt> [--times n] -- <command ...>')
    return 64
  }
  const found = differingOnly(readFileSync(logPath, 'utf8'))
  if ('reason' in found) {
    console.log(`no rerun: ${found.reason}`)
    return 1
  }
  const args = found.fns.flatMap((fn) => ['--fn', fn])
  for (let n = 1; n <= times; n++) {
    console.log(`rerun ${n}/${times} of ${found.fns.join(', ')}`)
    const run = spawnSync(command[0], [...command.slice(1), ...args], {
      stdio: 'inherit',
      env: { ...process.env, MAIN_DIFF_OUT: join(dirname(logPath), `rerun-${n}`) },
    })
    if (run.status !== 0) {
      console.log(`rerun ${n} differs too: the difference reproduces`)
      return 1
    }
  }
  const names = found.fns.join(', ')
  console.log(
    `::warning::the central process comparison differed in ${names} once and was equal in ${times} reruns`,
  )
  if (process.env.GITHUB_STEP_SUMMARY)
    appendFileSync(
      process.env.GITHUB_STEP_SUMMARY,
      `Central process comparison: ${names} differed once and was equal in ${times} reruns of ` +
        'those functions (a difference that does not reproduce; see the first run in gate.txt).\n',
    )
  return 0
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href)
  process.exitCode = main(process.argv.slice(2))
