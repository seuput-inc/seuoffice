import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { SPECS } from '../../crates/shell/e2e/native-host/specs.mjs'
import { mergeReports, missingResources, shareOf, specGroups, specSeconds } from './native-host.mjs'

const script = fileURLToPath(new URL('./native-host.mjs', import.meta.url))

test('every native-host spec runs in exactly one share, and no share is idle', () => {
  for (const count of [1, 2, 4, 6]) {
    const shares = Array.from({ length: count }, (_, index) => shareOf(SPECS, index, count))
    for (const share of shares) assert.ok(share.length > 0)
    assert.deepEqual(shares.flat().sort(), Object.keys(SPECS).sort())
  }
})

test('a spec and the spec its check is controlled by share a runner', () => {
  const controls = Object.entries(SPECS).flatMap(([name, spec]) =>
    (spec.expect ?? []).flatMap((e) => (e.rule?.control ? [[name, e.rule.control.spec]] : [])),
  )
  assert.ok(controls.length > 0)
  for (const count of [2, 4, 6]) {
    const shares = Array.from({ length: count }, (_, index) => shareOf(SPECS, index, count))
    for (const [name, control] of controls)
      assert.ok(
        shares.some((share) => share.includes(name) && share.includes(control)),
        `${name} and ${control} apart in ${count} shares`,
      )
  }
  const fake = {
    a: { runs: [{}], expect: [{ rule: { control: { spec: 'b' } } }] },
    b: { runs: [{}], expect: [] },
    c: { runs: [{}], expect: [{ rule: { control: { spec: 'a' } } }] },
    d: { runs: [{}], expect: [] },
  }
  assert.deepEqual(specGroups(fake), [['a', 'b', 'c'], ['d']])
  assert.throws(() =>
    specGroups({ a: { runs: [], expect: [{ rule: { control: { spec: 'x' } } }] } }),
  )
})

test('the shard command prints a list the run script selects as given', () => {
  const run = spawnSync(process.execPath, [script, 'shard', '1/4'], { encoding: 'utf8' })
  assert.equal(run.status, 0, run.stderr)
  assert.deepEqual(run.stdout.trim().split(','), shareOf(SPECS, 1, 4))
})

test('a spec killed on purpose costs more than one that exits', () => {
  assert.ok(specSeconds({ runs: [{ end: 'kill' }, {}] }) > specSeconds({ runs: [{}, {}] }))
})

test('the shares make one report only when they agree on the OS and the commit', () => {
  const share = (os, sha, n) => ({
    os,
    head_sha: sha,
    receipts: [{ channel: `c${n}` }],
    results: [{ spec: `s${n}` }],
  })
  assert.deepEqual(mergeReports([share('Windows', 'a', 1), share('Windows', 'a', 2)]), {
    os: 'Windows',
    head_sha: 'a',
    receipts: [{ channel: 'c1' }, { channel: 'c2' }],
    results: [{ spec: 's1' }, { spec: 's2' }],
  })
  assert.throws(() => mergeReports([share('Windows', 'a', 1), share('macOS', 'a', 2)]))
  assert.throws(() => mergeReports([share('Windows', 'a', 1), share('Windows', 'b', 2)]))
  assert.throws(() => mergeReports([]))
})

test('staging copies only what is built here and not in the bundle yet', () => {
  const resources = { 'a/out': 'modules/a', 'b/out': 'modules/b', 'c/out': 'modules/c' }
  const built = { 'a/out': '/x/a', 'b/out': '/x/b' }
  const scratch = mkdtempSync(join(tmpdir(), 'native-host-'))
  try {
    mkdirSync(join(scratch, 'modules/b'), { recursive: true })
    assert.deepEqual(
      missingResources(resources, scratch, (source) => built[source]),
      [['/x/a', 'modules/a']],
    )
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
})

test('merge puts every share back under one receipts.json, refuses a spec twice and names a missing one', () => {
  const scratch = mkdtempSync(join(tmpdir(), 'native-host-'))
  try {
    const share = (name, spec) => {
      const folder = join(scratch, name, 'e2e', 'native-host')
      mkdirSync(join(folder, spec, 'run-1', 'out'), { recursive: true })
      writeFileSync(join(folder, spec, 'run-1', 'out', 'native-ipc.jsonl'), '')
      writeFileSync(
        join(folder, 'receipts.json'),
        JSON.stringify({ os: 'macOS', head_sha: 'f', receipts: [{ spec }], results: [] }),
      )
      return join(scratch, name)
    }
    const out = join(scratch, 'out')
    const merged = spawnSync(
      process.execPath,
      [script, 'merge', out, share('s0', 'one'), share('s1', 'two')],
      { encoding: 'utf8' },
    )
    assert.equal(merged.status, 0, merged.stderr)
    const report = JSON.parse(readFileSync(join(out, 'receipts.json'), 'utf8'))
    assert.deepEqual(report.receipts, [{ spec: 'one' }, { spec: 'two' }])
    readFileSync(join(out, 'two', 'run-1', 'out', 'native-ipc.jsonl'))
    const twice = spawnSync(
      process.execPath,
      [script, 'merge', join(scratch, 'again'), share('s2', 'one'), share('s3', 'one')],
      { encoding: 'utf8' },
    )
    assert.notEqual(twice.status, 0)
    // a share that did not run its specs: what came is kept, and the merge fails naming the rest
    const out2 = join(scratch, 'partial')
    const partial = spawnSync(
      process.execPath,
      [script, 'merge', '--expect', 'one,two,three', out2, share('s4', 'one')],
      { encoding: 'utf8' },
    )
    assert.equal(partial.status, 1)
    assert.match(partial.stderr, /two, three/)
    assert.deepEqual(JSON.parse(readFileSync(join(out2, 'receipts.json'), 'utf8')).receipts, [
      { spec: 'one' },
    ])
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
})
