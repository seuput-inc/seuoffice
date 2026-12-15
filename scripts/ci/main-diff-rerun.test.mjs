import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { differingOnly } from './main-diff-rerun.mjs'

const script = fileURLToPath(new URL('./main-diff-rerun.mjs', import.meta.url))
const total = '53099 checks, 53082 equal, 1 differences, 16 listed, 2362 functions'
const differing =
  'subscription/status.detectSubscriptionLogins: 5 checks, 1 differences, 0 listed, 5 distinct'
const equal = 'registry.resolveEndpoint: 83 checks, 0 differences, 0 listed, 48 distinct'

test('only function differences are taken for a rerun, with their names', () => {
  assert.deepEqual(differingOnly([equal, differing, '', total].join('\n')), {
    fns: ['subscription/status.detectSubscriptionLogins'],
  })
  // the lines of a runner log carry a timestamp
  assert.deepEqual(
    differingOnly(`2026-12-14T14:23:22.1814754Z ${differing}\n2026-12-14T14:23:24.0Z ${total}`),
    { fns: ['subscription/status.detectSubscriptionLogins'] },
  )
})

test('every other reason of a failed comparison is not rerun', () => {
  const cases = [
    [equal, differing, 'STALE ledger entry x: it no longer reproduces', total],
    [equal, differing, 'GROUP b5-provider did not finish (1)', total],
    ['a.b: 3 checks, 0 differences, 0 listed, 1 distinct  FLOOR: fewer than two distinct', total],
    [equal, differing],
    [equal, total],
  ]
  for (const lines of cases) assert.ok('reason' in differingOnly(lines.join('\n')), lines.join())
})

test('the step passes only when every rerun of the functions is equal', () => {
  const scratch = mkdtempSync(join(tmpdir(), 'main-diff-rerun-'))
  try {
    const log = join(scratch, 'gate.txt')
    writeFileSync(log, [differing, total].join('\n'))
    const counter = join(scratch, 'count')
    writeFileSync(counter, '0')
    // a gate that fails on its second call and records the functions it was given
    const gate = join(scratch, 'gate.mjs')
    writeFileSync(
      gate,
      [
        "import { readFileSync, writeFileSync } from 'node:fs'",
        `const n = Number(readFileSync(${JSON.stringify(counter)}, 'utf8')) + 1`,
        `writeFileSync(${JSON.stringify(counter)}, String(n))`,
        "if (!process.argv.includes('--fn')) process.exit(3)",
        'process.exit(n >= Number(process.env.FAIL_AT ?? 99) ? 1 : 0)',
      ].join('\n'),
    )
    const run = (failAt) =>
      spawnSync(process.execPath, [script, '--log', log, '--', process.execPath, gate], {
        encoding: 'utf8',
        env: { ...process.env, FAIL_AT: String(failAt), GITHUB_STEP_SUMMARY: '' },
      })
    const passed = run(99)
    assert.equal(passed.status, 0, passed.stdout + passed.stderr)
    assert.match(passed.stdout, /::warning::/)
    writeFileSync(counter, '0')
    assert.equal(run(2).status, 1)
    writeFileSync(log, [differing, 'STALE ledger entry x: gone', total].join('\n'))
    writeFileSync(counter, '0')
    assert.equal(run(99).status, 1)
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
})
