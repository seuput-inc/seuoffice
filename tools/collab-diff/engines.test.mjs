/**
 * The JavaScript client engine of packages/collab, unchanged, against the
 * Rust server over real WebSockets: several editors make seeded random edits
 * while their connections break, then everyone must reach the same document,
 * every edit must be in the log exactly once, a saved file must be the state
 * of its version, and a late joiner must reach the same state.
 */
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { setTimeout as sleep } from 'node:timers/promises'

import { principalQuery, startRustServer } from './rust-server.mjs'

const { joinCollab } = await import('../../packages/collab/src/client/join.ts')
const { toyLines, toyMap } = await import('../../packages/collab/src/conformance/toys.ts')

/** mulberry32: the same edits on every run of a seed */
function seeded(seed) {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = a
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

/** A CollabLink over one WebSocket at a time; `breakNow` ends it as a network failure would */
function webSocketLink(url, frames) {
  let ws = null
  const handlers = new Set()
  const emit = (event) => {
    for (const handler of handlers) handler(event)
  }
  return {
    open() {
      if (ws) return
      const socket = new WebSocket(url)
      socket.binaryType = 'arraybuffer'
      ws = socket
      socket.onopen = () => ws === socket && emit({ type: 'open' })
      socket.onmessage = (event) => {
        if (ws !== socket) return
        const frame = typeof event.data === 'string' ? event.data : new Uint8Array(event.data)
        frames?.push(frame)
        emit({ type: 'frame', frame })
      }
      socket.onclose = () => {
        if (ws !== socket) return
        ws = null
        emit({ type: 'close' })
      }
    },
    send(frame) {
      if (ws?.readyState === WebSocket.OPEN) ws.send(frame)
    },
    close() {
      const socket = ws
      ws = null
      socket?.close()
    },
    subscribe(handler) {
      handlers.add(handler)
      return () => handlers.delete(handler)
    },
    breakNow() {
      ws?.close()
    },
  }
}

async function until(what, check, ms = 20_000) {
  const deadline = Date.now() + ms
  while (!(await check())) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`)
    await sleep(20)
  }
}

/** One page: its link, editor, session and the ops it emitted */
async function openPage(url, toy, file, userId, { canEdit = true, frames } = {}) {
  const query = principalQuery({ documentId: 'doc', userId, name: `Name of ${userId}`, canEdit })
  const link = webSocketLink(`${url}?${query}`, frames)
  const join = await joinCollab(link, { format: toy.format, bytes: file })
  const editor = toy.open(join.baseBytes)
  const emitted = []
  const adapter = {
    encode: editor.encode,
    decode: editor.decode,
    integrate: editor.integrate,
    confirmed: editor.confirmed,
    fingerprint: editor.fingerprint,
    setEditable: editor.setEditable,
    produceFile: editor.produceFile,
    listen: (emit) =>
      editor.listen((ops) => {
        for (const op of ops) emitted.push(op.id)
        emit(ops)
      }),
  }
  const session = join.attach(adapter)
  return { userId, link, editor, session, emitted }
}

async function run(toy, seed) {
  const server = await startRustServer()
  const pages = []
  try {
    const random = seeded(seed)
    const file = toy.file()
    for (const user of ['a', 'b', 'c']) pages.push(await openPage(server.url, toy, file, user))
    const viewer = await openPage(server.url, toy, file, 'viewer', { canEdit: false })
    pages.push(viewer)
    const editors = pages.slice(0, 3)
    let made = 0
    let breaks = 0
    for (let step = 0; step < 300; step++) {
      const page = editors[Math.floor(random() * editors.length)]
      const roll = random()
      if (roll < 0.04) {
        page.link.breakNow()
        breaks += 1
      } else if (roll < 0.85) {
        if (page.editor.edit(random, `${page.userId}.${made}`)) made += 1
      }
      if (random() < 0.3) await sleep(Math.floor(random() * 8))
    }
    const everyone = pages
    const statuses = () => everyone.map((page) => page.session.status())
    await until('every page live, confirmed and at one version', () => {
      const all = statuses()
      return all.every(
        (status) =>
          status.phase === 'live' && status.unconfirmed === 0 && status.version === all[0].version,
      )
    })
    for (const status of statuses()) assert.equal(status.failure, undefined)
    const head = statuses()[0].version
    const prints = await Promise.all(everyone.map((page) => page.editor.fingerprint()))
    assert.equal(new Set(prints).size, 1, `seed ${seed}: the pages differ`)

    // every op any page emitted is in the log exactly once, in a late joiner's frames
    const frames = []
    const late = await openPage(server.url, toy, file, 'late', { canEdit: false, frames })
    pages.push(late)
    await until('the late joiner', () => late.session.status().version === head)
    assert.equal(
      await late.editor.fingerprint(),
      prints[0],
      `seed ${seed}: the late joiner differs`,
    )
    const logged = frames
      .filter((frame) => typeof frame === 'string' && frame.startsWith('{"t":"change"'))
      .flatMap((frame) => JSON.parse(frame).ops.map((op) => op.id))
    const sent = pages.flatMap((page) => page.emitted)
    assert.deepEqual([...logged].sort(), [...sent].sort(), `seed ${seed}: the log is not the edits`)

    // a saved file is the state of its version, and every page hears it was saved
    const saver = editors[0].session
    const saved = await saver.save()
    assert.equal(saved.version, head)
    saver.reportSaved(saved.version)
    await until('the saved version everywhere', () =>
      pages.every((page) => page.session.status().saved === saved.version),
    )
    assert.equal(
      await toy.open(saved.bytes).fingerprint(),
      prints[0],
      `seed ${seed}: the saved file differs`,
    )
    return { head, made, breaks }
  } finally {
    for (const page of pages) page.session.close()
    await server.stop()
  }
}

describe('the JavaScript client engine against the Rust server', () => {
  for (const seed of [1, 2, 3]) {
    it(`toy lines, seed ${seed}: edits, broken connections, a late joiner and a save`, async () => {
      const { head, made, breaks } = await run(toyLines, seed)
      assert.ok(made > 50 && head > 0, `seed ${seed}: only ${made} edits`)
      assert.ok(breaks > 0, `seed ${seed}: no connection broke`)
    })
  }

  it('toy map, seed 4', async () => {
    const { head } = await run(toyMap, 4)
    assert.ok(head > 0)
  })
})
