import assert from 'node:assert/strict'
import { once } from 'node:events'
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { suffixFeed } from './g6-feed.mjs'
import {
  initialReport,
  recordArrival,
  recordRollback,
  targets,
  verifyExecutionComplete,
} from './g6-run.mjs'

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

test('loopback requires all §1 flags, recovery UI on Hop-1, and differential range download on Hop-2', async (t) => {
  let stage = 'first'
  const plan = feeds(t),
    { server, observed, stats } = suffixFeed(plan, () => stage)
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
    localStorageImport: true,
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    recoveryListObserved: true,
    document: 'a'.repeat(64),
    profile: '/guest/profile',
  }
  // Omitting any §1 item or recoveryListObserved on Hop-1 must fail closed.
  for (const field of [
    'recent',
    'localStorageImport',
    'settings',
    'aiKey',
    'projectChat',
    'recovery',
    'recoveryListObserved',
  ]) {
    const missing = { ...arrival }
    delete missing[field]
    assert.throws(() => recordArrival(result, plan, missing, observed, stats), `missing ${field}`)
    assert.throws(
      () => recordArrival(result, plan, { ...arrival, [field]: false }, observed, stats),
      `false ${field}`,
    )
  }
  recordArrival(result, plan, arrival, observed, stats)
  assert.throws(() => recordArrival(result, plan, arrival, observed, stats))

  // Hop-2 whole-file download without differential blockmap ranges must fail closed.
  stage = 'next'
  assert.equal((await get('example-1.0.0-stable.zip')).status, 404)
  assert.match(await (await get('stable-mac.yml')).text(), /1\.0\.1/)
  const arrived = {
    stage: 'next',
    version: '1.0.1',
    recent: true,
    localStorageImport: true,
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    document: 'a'.repeat(64),
    profile: '/guest/profile',
  }
  assert.throws(() => recordArrival(result, plan, arrived, observed, stats))
  assert.equal(await (await get('example-1.0.1-stable.zip')).text(), 'payload-next')
  assert.throws(
    () => recordArrival(result, plan, arrived, observed, stats),
    /differential|blockmap/i,
    'whole-file fallback on Hop-2 must not pass',
  )
})

test('manifests cannot escape the staged files or override a download with an external URL', (t) => {
  const plan = feeds(t)
  writeFileSync(
    plan.first.files.find((file) => file.kind === 'feed').path,
    'version: 1.0.0\nfiles:\n  - url: https://example.invalid/file.exe\npath: file.exe\n',
  )
  assert.throws(() => suffixFeed(plan, () => 'first'), /nonlocal/)
})

test('next stage serves previous blockmap for differential download and passes Hop-2 with range evidence', async (t) => {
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
  assert.equal((await get('example-1.0.0-stable.zip')).status, 404)
  assert.equal(await (await get('example-1.0.0-stable.zip.blockmap')).text(), 'blockmap-first')
  assert.equal(await (await get('example-1.0.1-stable.zip.blockmap')).text(), 'blockmap-next')
  assert.match(await (await get('stable-mac.yml')).text(), /1\.0\.1/)
  const range = await get('example-1.0.1-stable.zip', { headers: { range: 'bytes=0-3' } })
  assert.equal(range.status, 206)
  assert.equal(await range.text(), 'payl')
  assert.deepEqual(feed.stats('next'), {
    installerBytes: 12,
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
  assert.throws(() => recordArrival(result, plan, baseArrival, feed.observed))
  for (const override of [{ profile: 'C:\\other' }, { document: 'b'.repeat(64) }]) {
    assert.throws(() =>
      recordArrival(result, plan, { ...baseArrival, ...override }, feed.observed, feed.stats),
    )
  }
  recordArrival(result, plan, baseArrival, feed.observed, feed.stats)
  assert.deepEqual(
    result.hops.map((h) => h.status),
    ['BLOCKED', 'PASSED', 'PASSED'],
  )
  assert.deepEqual(result.hops[2].download, feed.stats('next'))
})

test('recordRollback verifies Hop-1 and Hop-2 Windows NSIS fault recovery and rejects missing evidence', (t) => {
  const plan = feeds(t)
  plan.bridge = { version: '0.12.62', installer: 'bridge.exe' }

  // Hop-1 (Electron -> Tauri) lock-file rollback
  const hop1 = initialReport('win32', 'latest', 'lock-file', 'first')
  assert.equal(hop1.fault, 'lock-file')
  assert.equal(hop1.faultStage, 'first')
  hop1.hops[1].status = 'RUNNING'
  const observedFirst = (stage) => stage === 'first'
  const hop1Evidence = {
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
    uninstallRestored: true,
    autoRestarted: true,
    installerExitCode: 5,
  }
  assert.throws(() =>
    recordRollback(hop1, plan, { ...hop1Evidence, autoRestarted: false }, observedFirst),
  )
  assert.throws(() =>
    recordRollback(hop1, plan, { ...hop1Evidence, installerExitCode: 0 }, observedFirst),
  )
  recordRollback(hop1, plan, hop1Evidence, observedFirst)
  assert.equal(hop1.hops[1].status, 'PASSED')
  assert.equal(hop1.hops[2].status, 'SKIPPED')

  // Hop-2 (Tauri -> Tauri) block-start rollback must verify Uninstall restoration and auto-restart
  const hop2 = initialReport('win32', 'latest', 'block-start', 'next')
  assert.equal(hop2.faultStage, 'next')
  hop2.hops[1].status = 'PASSED'
  hop2.hops[1].version = '1.0.0'
  hop2.hops[1].profile = 'C:\\profile'
  hop2.hops[1].document = 'b'.repeat(64)
  hop2.hops[2].status = 'RUNNING'
  const observedNext = (stage) => stage === 'next'
  const hop2Evidence = {
    stage: 'next',
    fault: 'block-start',
    rolledBackTo: '1.0.0',
    profile: 'C:\\profile',
    document: 'b'.repeat(64),
    recent: true,
    localStorageImport: true,
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    uninstallRestored: true,
    autoRestarted: true,
    installerExitCode: 3,
  }
  assert.throws(() =>
    recordRollback(hop2, plan, { ...hop2Evidence, uninstallRestored: false }, observedNext),
  )
  assert.throws(() =>
    recordRollback(hop2, plan, { ...hop2Evidence, rolledBackTo: '0.12.62' }, observedNext),
  )
  assert.throws(() =>
    recordRollback(hop2, plan, { ...hop2Evidence, installerExitCode: 0 }, observedNext),
  )
  recordRollback(hop2, plan, hop2Evidence, observedNext)
  assert.equal(hop2.hops[2].status, 'PASSED')
  assert.equal(hop2.hops[2].rolledBackTo, '1.0.0')
  assert.equal(hop2.hops[2].uninstallRestored, true)
  assert.doesNotThrow(() => verifyExecutionComplete(hop2, plan))

  // P0-4 regression: Hop-2 fault run must NEVER pass if Hop-2 completes as a normal arrival instead of rolling back.
  const hop2NoFault = initialReport('win32', 'latest', 'block-start', 'next')
  hop2NoFault.hops[1].status = 'PASSED'
  hop2NoFault.hops[1].version = '1.0.0'
  hop2NoFault.hops[1].profile = 'C:\\profile'
  hop2NoFault.hops[1].document = 'b'.repeat(64)
  hop2NoFault.hops[2].status = 'RUNNING'
  const normalNextArrival = {
    stage: 'next',
    version: '1.0.1',
    recent: true,
    localStorageImport: true,
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    document: 'b'.repeat(64),
    profile: 'C:\\profile',
  }
  const fakeStats = () => ({
    installerBytes: 100,
    rangeRequests: 2,
    rangeBytes: 20,
    wholeFile: false,
    blockMapRead: true,
    previousBlockMapRead: true,
  })
  assert.throws(
    () => recordArrival(hop2NoFault, plan, normalNextArrival, observedNext, fakeStats),
    /rollback/i,
    'recordArrival must reject normal arrival on the fault-injection hop',
  )
  // Even if hop 2 were forced into a normal PASSED arrival state, verifyExecutionComplete must reject it.
  const spoofed = initialReport('win32', 'latest', 'block-start', 'next')
  spoofed.hops[1] = { from: 'bridge', to: 'first', status: 'PASSED', version: '1.0.0' }
  spoofed.hops[2] = { from: 'first', to: 'next', status: 'PASSED', version: '1.0.1' }
  assert.throws(
    () => verifyExecutionComplete(spoofed, plan),
    /rollback|fault/i,
    'verifyExecutionComplete must fail when Hop-2 fault did not execute a verified rollback',
  )
})
