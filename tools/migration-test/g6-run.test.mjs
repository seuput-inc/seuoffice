import assert from 'node:assert/strict'
import { once } from 'node:events'
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { suffixFeed } from './g6-feed.mjs'
import { initialReport, recordArrival, recordRollback, targets } from './g6-run.mjs'

const sha = '1'.repeat(40)
const pins = {
  G6_CHANNEL: 'stable',
  G6_BRIDGE: `1:0.12.52:${sha}`,
  TO_RUN: '2',
  TO_VERSION: '0.13.9',
  TO_SOURCE_SHA: sha,
  NEXT_RUN: '2',
  NEXT_VERSION: '0.13.10',
  NEXT_SOURCE_SHA: sha,
}
test('one attested run can supply two different ordered versions, not the same build twice', () => {
  assert.equal(targets(pins)[2][1], '0.13.10')
  for (const change of [
    { NEXT_VERSION: '0.13.9' },
    { TO_VERSION: '0.12.51' },
    { G6_BRIDGE: '1:0.12.52:main' },
    { NEXT_RUN: '' },
  ]) {
    assert.throws(() => targets({ ...pins, ...change }))
  }
})

function feeds(t) {
  const dir = mkdtempSync(join(tmpdir(), 'g6-feed-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const plan = {}
  for (const [i, stage] of ['first', 'next'].entries()) {
    const version = `1.0.${i}`,
      name = `example-${version}-stable.zip`
    const sub = join(dir, stage),
      installer = join(sub, name),
      blockmap = join(sub, `${name}.blockmap`),
      yml = join(sub, 'stable-mac.yml')
    mkdirSync(sub)
    writeFileSync(installer, `payload-${stage}`)
    writeFileSync(blockmap, `blockmap-${stage}`)
    writeFileSync(
      yml,
      `version: ${version}\nfiles:\n  - url: ${name}\n    sha512: c2hh\n    size: 12\npath: ${name}\nsha512: c2hh\n`,
    )
    plan[stage] = {
      version,
      installer,
      files: [
        { kind: 'archive', path: installer },
        { kind: 'blockmap', path: blockmap },
        { kind: 'feed', path: yml },
      ],
    }
  }
  return plan
}

test('loopback offers only the staged channel and a partial payload is not an installation', async (t) => {
  let stage = 'first'
  const plan = feeds(t),
    { server, observed } = suffixFeed(plan, () => stage)
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => {
    server.closeAllConnections()
    server.close()
  })
  const get = (p, init) => fetch(`http://127.0.0.1:${server.address().port}/${p}`, init)
  assert.equal((await get('latest-mac.yml')).status, 404)
  assert.equal((await get('example-1.0.1-stable.zip')).status, 404)
  assert.match(await (await get('stable-mac.yml')).text(), /1\.0\.0/)
  await get('example-1.0.0-stable.zip', { method: 'HEAD' })
  assert.equal(observed('first'), false)
  const range = await get('example-1.0.0-stable.zip', { headers: { range: 'bytes=2-4' } })
  assert.equal(range.status, 206)
  assert.equal(await range.text(), 'ylo')
  assert.equal(observed('first'), true)
  const result = initialReport('darwin', 'stable')
  result.hops[1].status = 'RUNNING'
  const arrival = {
    stage: 'first',
    version: '1.0.0',
    recent: true,
    document: 'a'.repeat(64),
    profile: '/guest/profile',
  }
  assert.throws(() => recordArrival(result, plan, { ...arrival, recent: false }, observed))
  recordArrival(result, plan, arrival, observed)
  assert.throws(() => recordArrival(result, plan, arrival, observed))
  stage = 'next'
  assert.equal((await get('example-1.0.0-stable.zip')).status, 404)
  assert.match(await (await get('stable-mac.yml')).text(), /1\.0\.1/)
  const arrived = { ...arrival, stage, version: '1.0.1' }
  assert.throws(() => recordArrival(result, plan, arrived, observed))
  assert.equal(await (await get('example-1.0.1-stable.zip')).text(), 'payload-next')
  for (const override of [{ profile: '/another' }, { document: 'b'.repeat(64) }]) {
    assert.throws(() => recordArrival(result, plan, { ...arrived, ...override }, observed))
  }
  recordArrival(result, plan, arrived, observed)
  assert.deepEqual(
    result.hops.map((h) => h.status),
    ['BLOCKED', 'PASSED', 'PASSED'],
  )
  assert.equal(result.g6, 'BLOCKED')
  assert.equal(result.promotable, false)
})

test('manifests cannot escape the staged files or override a download with an external URL', (t) => {
  const plan = feeds(t)
  writeFileSync(
    plan.first.files.find((file) => file.kind === 'feed').path,
    'version: 1.0.0\nfiles:\n  - url: https://example.invalid/file.exe\npath: file.exe\n',
  )
  assert.throws(() => suffixFeed(plan, () => 'first'), /nonlocal/)
})

test('next stage serves previous blockmap for differential download and tracks range telemetry', async (t) => {
  let stage = 'next'
  const plan = feeds(t)
  const feed = suffixFeed(plan, () => stage)
  feed.server.listen(0, '127.0.0.1')
  await once(feed.server, 'listening')
  t.after(() => {
    feed.server.closeAllConnections()
    feed.server.close()
  })
  const get = (p, init) => fetch(`http://127.0.0.1:${feed.server.address().port}/${p}`, init)
  // Previous installer remains forbidden, while previous blockmap is served for differential update.
  assert.equal((await get('example-1.0.0-stable.zip')).status, 404)
  assert.equal(await (await get('example-1.0.0-stable.zip.blockmap')).text(), 'blockmap-first')
  assert.equal(await (await get('example-1.0.1-stable.zip.blockmap')).text(), 'blockmap-next')
  assert.match(await (await get('stable-mac.yml')).text(), /1\.0\.1/)
  const range = await get('example-1.0.1-stable.zip', { headers: { range: 'bytes=0-3' } })
  assert.equal(range.status, 206)
  assert.equal(await range.text(), 'payl')
  assert.deepEqual(feed.stats('next'), {
    rangeRequests: 1,
    rangeBytes: 4,
    wholeFile: false,
    blockMapRead: true,
    previousBlockMapRead: true,
  })

  const result = initialReport('win32', 'stable')
  result.hops[1].status = 'PASSED'
  result.hops[1].profile = 'C:\\profile'
  result.hops[1].document = 'a'.repeat(64)
  result.hops[2].status = 'RUNNING'
  const baseArrival = {
    stage: 'next',
    version: '1.0.1',
    recent: true,
    localStorageImport: true,
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    document: 'a'.repeat(64),
    profile: 'C:\\profile',
  }
  assert.throws(() =>
    recordArrival(result, plan, { ...baseArrival, localStorageImport: false }, feed.observed),
  )
  assert.throws(() => recordArrival(result, plan, { ...baseArrival, aiKey: false }, feed.observed))
  recordArrival(result, plan, baseArrival, feed.observed, feed.stats)
  assert.equal(result.hops[2].localStorageImport, true)
  assert.equal(result.hops[2].settings, true)
  assert.equal(result.hops[2].aiKey, true)
  assert.equal(result.hops[2].projectChat, true)
  assert.equal(result.hops[2].recovery, true)
  assert.deepEqual(result.hops[2].download, feed.stats('next'))
})

test('recordRollback verifies Windows NSIS fault recovery back to the bridge version and rejects mismatches', (t) => {
  const plan = feeds(t)
  plan.bridge = { version: '0.12.62', installer: 'bridge.exe' }
  const report = initialReport('win32', 'latest', 'lock-file')
  assert.equal(report.fault, 'lock-file')
  report.hops[1].status = 'RUNNING'
  const observed = (stage) => stage === 'first'
  const evidence = {
    stage: 'first',
    fault: 'lock-file',
    rolledBackTo: '0.12.62',
    profile: 'C:\\profile',
    document: 'b'.repeat(64),
    recent: true,
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
  }
  assert.throws(() =>
    recordRollback(report, plan, { ...evidence, rolledBackTo: '1.0.0' }, observed),
  )
  assert.throws(() => recordRollback(report, plan, { ...evidence, recovery: false }, observed))
  recordRollback(report, plan, evidence, observed)
  assert.equal(report.hops[1].status, 'PASSED')
  assert.equal(report.hops[1].fault, 'lock-file')
  assert.equal(report.hops[1].rolledBackTo, '0.12.62')
  assert.equal(report.hops[2].status, 'SKIPPED')
})
