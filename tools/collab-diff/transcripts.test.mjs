/**
 * The same scenarios, frame by frame, against the JavaScript server
 * (packages/collab, in this process, over fake sockets) and the Rust server
 * (crates/collab-server's binary, over real WebSockets). Every frame each
 * socket receives, and how each socket was closed, must be the same text,
 * byte for byte. Ids the servers draw at random (epochs, clients) are
 * numbered in the order they first appear before comparing.
 */
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { describe, it } from 'node:test'
import { setTimeout as sleep } from 'node:timers/promises'

import { principalQuery, startRustServer } from './rust-server.mjs'

const { createServerCore } = await import('../../packages/collab/src/server/server.ts')
const { memoryStore } = await import('../../packages/collab/src/server/store.ts')

/** long enough for a socket's frames to arrive and a 100 ms selection throttle to pass */
const SETTLE_MS = 160

const BASE = new TextEncoder().encode('base file')
const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex')
const HASH = sha256(BASE)
const FORMAT = { name: 'toy', schema: 1 }

const hello = (extra = {}) =>
  JSON.stringify({ t: 'hello', p: 1, format: FORMAT, fileHash: HASH, ...extra })
const submit = (seq, base, ops) => JSON.stringify({ t: 'submit', seq, base, ops })
const principal = (userId, canEdit = true, extra = {}) => ({
  documentId: 'doc',
  userId,
  name: `Name of ${userId}`,
  canEdit,
  ...extra,
})

function binary(bytes) {
  return `<binary ${bytes.byteLength} ${sha256(bytes)}>`
}

/**
 * What both sides share: frames of one socket go out in a row, but another
 * socket's frame, a new socket or a hang-up first waits until the earlier
 * ones were handled. Over real sockets the server could otherwise read two
 * sockets' frames in either order.
 */
class Side {
  async step(name) {
    if (this.pending !== undefined && this.pending !== name) await this.settle()
    this.pending = name
  }

  async send(name, frame) {
    await this.step(name)
    this.deliver(name, frame)
  }

  async connect(name, who) {
    await this.step(null)
    await this.open(name, who)
  }

  async hangUp(name) {
    await this.step(null)
    this.drop(name)
  }

  async settle() {
    this.pending = undefined
    await this.wait()
  }
}

/** The JavaScript server in this process, over sockets that record what they get */
class JsSide extends Side {
  constructor(limits) {
    super()
    this.server = createServerCore({ store: memoryStore(), limits })
    this.sockets = new Map()
  }

  async open(name, who) {
    const log = []
    let onMessage = () => {}
    let onClose = () => {}
    this.server.accept(
      {
        send: (frame) => log.push(typeof frame === 'string' ? frame : binary(frame)),
        close: (code, reason) => log.push(`<close ${code} ${reason}>`),
        onMessage: (handler) => (onMessage = handler),
        onClose: (handler) => (onClose = handler),
      },
      who,
    )
    this.sockets.set(name, { log, receive: (frame) => onMessage(frame), hangUp: () => onClose() })
  }

  deliver(name, frame) {
    this.sockets.get(name).receive(frame)
  }

  drop(name) {
    this.sockets.get(name).hangUp()
  }

  async wait() {
    await sleep(SETTLE_MS)
    await this.server.idle()
  }

  logs() {
    return [...this.sockets].map(([name, socket]) => [name, socket.log])
  }

  async stop() {
    await this.server.close()
  }
}

/** The Rust server's binary, over WebSockets that record what they get */
class RustSide extends Side {
  static async start(args) {
    const side = new RustSide()
    side.process = await startRustServer(args)
    side.sockets = new Map()
    return side
  }

  async open(name, who) {
    const log = []
    const ws = new WebSocket(`${this.process.url}?${principalQuery(who)}`)
    ws.binaryType = 'arraybuffer'
    const socket = { ws, log, hungUp: false }
    ws.onmessage = (event) =>
      log.push(typeof event.data === 'string' ? event.data : binary(new Uint8Array(event.data)))
    ws.onclose = (event) => {
      if (!socket.hungUp) log.push(`<close ${event.code} ${event.reason}>`)
    }
    this.sockets.set(name, socket)
    await new Promise((resolve, reject) => {
      ws.onopen = resolve
      ws.onerror = () => reject(new Error(`${name} could not connect`))
    })
  }

  deliver(name, frame) {
    const socket = this.sockets.get(name)
    if (socket.ws.readyState === WebSocket.OPEN) socket.ws.send(frame)
  }

  drop(name) {
    const socket = this.sockets.get(name)
    socket.hungUp = true
    socket.ws.close()
  }

  async wait() {
    // wait until no socket received anything for a while
    let before = -1
    await sleep(SETTLE_MS)
    for (let quiet = 0; quiet < 2;) {
      const total = [...this.sockets.values()].reduce((sum, socket) => sum + socket.log.length, 0)
      quiet = total === before ? quiet + 1 : 0
      before = total
      await sleep(40)
    }
  }

  logs() {
    return [...this.sockets].map(([name, socket]) => [name, socket.log])
  }

  async stop() {
    for (const socket of this.sockets.values()) {
      socket.hungUp = true
      socket.ws.close()
    }
    await this.process.stop()
  }
}

/** The JSON of the last frame of `name` whose `t` is `kind` */
function lastOf(side, name, kind) {
  const log = side.sockets.get(name).log
  for (let i = log.length - 1; i >= 0; i--) {
    if (!log[i].startsWith('{')) continue
    const frame = JSON.parse(log[i])
    if (frame.t === kind) return frame
  }
  throw new Error(`${name} has no ${kind} frame`)
}

const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}/g

function normalized(logs) {
  const ids = new Map()
  return logs.map(([name, log]) => [
    name,
    log.map((entry) =>
      entry.replace(UUID, (id) => {
        if (!ids.has(id)) ids.set(id, `<id ${ids.size + 1}>`)
        return ids.get(id)
      }),
    ),
  ])
}

/** `rust`: the binary's flags for the limits `js` gives the JavaScript server */
async function compare(scenario, { js = {}, rust = [] } = {}) {
  const left = new JsSide(js)
  const right = await RustSide.start(rust)
  try {
    await scenario(left)
    await scenario(right)
    const expected = normalized(left.logs())
    const actual = normalized(right.logs())
    assert.ok(
      expected.some(([, log]) => log.length > 0),
      'the scenario produced no frames',
    )
    assert.deepEqual(actual, expected)
    return expected
  } finally {
    await left.stop()
    await right.stop()
  }
}

/** Connect `name` as `who` and say hello; a seeder sends the base */
async function join(side, name, who, extra = {}, base = BASE) {
  await side.connect(name, who)
  await side.send(name, hello(extra))
  await side.settle()
  const log = side.sockets.get(name).log
  if (log.at(-1) === '{"t":"need_base"}') {
    await side.send(name, base)
    await side.settle()
  }
}

describe('the Rust server answers every frame as the JavaScript server does', () => {
  it('seeding, joining, edits, acks, stale and duplicate submits, saves', async () => {
    await compare(async (side) => {
      await join(side, 'a', principal('a'), { presence: true })
      await join(side, 'b', principal('b'), { fileHash: '0'.repeat(64) })
      await join(side, 'viewer', principal('viewer', false))
      await side.send('a', submit(1, 0, [{ b: 1.0, 0: 'x' }]))
      await side.send('b', submit(1, 0, ['late']))
      await side.settle()
      await side.send('a', submit(1, 0, [{ b: 1.0, 0: 'x' }]))
      await side.send('b', submit(1, 1, ['rebased']))
      await side.settle()
      await side.send('a', JSON.stringify({ t: 'saved', v: 2 }))
      await side.settle()
      await side.send('a', JSON.stringify({ t: 'saved', v: 1 }))
      await side.send('viewer', JSON.stringify({ t: 'saved', v: 2 }))
      await side.settle()
      await side.send('b', JSON.stringify({ t: 'saved', v: 3 }))
      await side.settle()
      await side.send('a', submit(2, 2, []))
      await side.settle()
    })
  })

  it('frames it cannot read or did not expect', async () => {
    const frames = [
      'not json',
      '[]',
      '{"t":"nope"}',
      submit(1, 0, []),
      JSON.stringify({ t: 'hello', p: 2, format: FORMAT, fileHash: HASH }),
      JSON.stringify({ t: 'hello', p: 1, format: FORMAT, fileHash: HASH.toUpperCase() }),
      JSON.stringify({ t: 'hello', p: 1, format: { name: '', schema: 1 }, fileHash: HASH }),
      JSON.stringify({ t: 'hello', p: 1, format: FORMAT, fileHash: HASH, resume: null }),
      JSON.stringify({ t: 'fingerprint', v: 0, fp: 'x' }),
      JSON.stringify({ t: 'saved', v: 0 }),
      JSON.stringify({ t: 'submit', seq: -1, base: 0, ops: [] }),
      JSON.stringify({ t: 'submit', seq: 1.5, base: 0, ops: [] }),
      '{"t":"submit","seq":1,"base":0,"ops":{}}',
    ]
    await compare(async (side) => {
      for (const [i, frame] of frames.entries()) {
        await side.connect(`s${i}`, principal(`u${i}`))
        await side.send(`s${i}`, frame)
      }
      await side.connect('bytes', principal('bytes'))
      await side.send('bytes', new Uint8Array([1, 2, 3]))
      // a selection before hello is dropped without an answer
      await side.connect('early', principal('early'))
      await side.send('early', JSON.stringify({ t: 'presence', v: 0, at: 1 }))
      await side.settle()
      await join(side, 'twice', principal('twice'))
      await side.send('twice', hello())
      await side.settle()
    })
  })

  it('viewers wait for an epoch, and seeding passes on when the seeder leaves', async () => {
    await compare(async (side) => {
      await side.connect('viewer', principal('viewer', false))
      await side.send('viewer', hello({ presence: true }))
      await side.connect('first', principal('first'))
      await side.send('first', hello())
      await side.connect('second', principal('second'))
      await side.send('second', hello({ presence: true }))
      await side.settle()
      await side.hangUp('first')
      await side.settle()
      await side.send('second', BASE)
      await side.settle()
      // a base after the epoch exists, or from a socket that was not asked
      await side.send('second', BASE)
      await side.settle()
    })
  })

  it('resumes, connection attempts and client ids that belong to another user', async () => {
    await compare(async (side) => {
      await join(side, 'a', principal('a'))
      await side.send('a', submit(1, 0, ['one']))
      await side.settle()
      await side.send('a', submit(2, 1, ['two']))
      await side.settle()
      const { client, epoch } = lastOf(side, 'a', 'welcome')
      const resume = (v, attempt, extra = {}) =>
        hello({ resume: { epoch, client, v, attempt, ...extra } })
      await side.hangUp('a')
      await side.settle()
      await side.connect('a2', principal('a'))
      await side.send('a2', resume(1, 2))
      await side.settle()
      await side.connect('a1', principal('a'))
      await side.send('a1', resume(0, 1))
      await side.settle()
      await side.connect('a3', principal('a'))
      await side.send('a3', resume(2, 3))
      await side.settle()
      await side.connect('other', principal('other'))
      await side.send('other', resume(0, 9))
      await side.settle()
      await side.connect('elsewhere', principal('a'))
      await side.send('elsewhere', hello({ resume: { epoch: 'gone', client, v: 0, attempt: 10 } }))
      await side.connect('ahead', principal('a'))
      await side.send('ahead', resume(3, 11))
      await side.connect('history', principal('a'))
      await side.send(
        'history',
        hello({ resume: { epoch, client: 'history:x', v: 0, attempt: 1 } }),
      )
      await side.settle()
    })
  })

  it('other formats, and a seeder whose file is not the current one', async () => {
    await compare(async (side) => {
      await side.connect('stale copy', principal('a', true, { fileHash: 'f'.repeat(64) }))
      await side.send('stale copy', hello())
      await side.settle()
      await join(side, 'a', principal('a', true, { fileHash: HASH }))
      await side.connect('newer schema', principal('b'))
      await side.send('newer schema', hello({ format: { name: 'toy', schema: 2 } }))
      await side.connect('other editor', principal('c'))
      await side.send('other editor', hello({ format: { name: 'other', schema: 1 } }))
      await side.settle()
    })
  })

  it('selections: negotiation, late joiners, bounds and departures', async () => {
    const room = 4096 - JSON.stringify({ t: 'presence', v: 0, at: '' }).length
    await compare(async (side) => {
      await join(side, 'a', principal('a'), { presence: true })
      await join(side, 'b', principal('b'), { presence: true })
      await join(side, 'legacy', principal('legacy'))
      await join(side, 'viewer', principal('viewer', false), { presence: true })
      await side.send(
        'a',
        JSON.stringify({ t: 'presence', client: 'spoof', v: 0, at: { from: 2, to: 4 } }),
      )
      await side.send('legacy', JSON.stringify({ t: 'presence', v: 0, at: 'not negotiated' }))
      await side.settle()
      await join(side, 'late', principal('late', false), { presence: true })
      await side.send('b', JSON.stringify({ t: 'presence', v: 1, at: 'future' }))
      await side.send('b', `{"t":"presence","v":0,"at":${'['.repeat(70)}0${']'.repeat(70)}}`)
      await side.settle()
      await side.send('b', JSON.stringify({ t: 'presence', v: 0, at: 'é'.repeat(room / 2) }))
      await side.settle()
      await side.send('viewer', JSON.stringify({ t: 'presence', v: 0, at: 'é' }).padEnd(4096))
      await side.settle()
      await side.send('a', submit(1, 0, [1]))
      await side.settle()
      await side.send('b', JSON.stringify({ t: 'presence', v: 0, at: 'stale' }))
      await side.send('a', JSON.stringify({ t: 'presence', v: 1, at: null }))
      await side.settle()
      await side.send('b', JSON.stringify({ t: 'presence', v: 1, at: [1, { x: -0 }] }))
      await side.settle()
      await side.hangUp('b')
      await side.settle()
    })
  })

  it('fingerprints: viewers are not compared, two editors that differ end the epoch', async () => {
    await compare(async (side) => {
      await join(side, 'a', principal('a'))
      await join(side, 'b', principal('b'))
      await join(side, 'viewer', principal('viewer', false))
      await side.send('a', submit(1, 0, ['x']))
      await side.settle()
      for (const name of ['a', 'b'])
        await side.send(name, JSON.stringify({ t: 'fingerprint', v: 1, fp: 'same' }))
      await side.send('viewer', JSON.stringify({ t: 'fingerprint', v: 1, fp: 'viewer' }))
      await side.send('a', JSON.stringify({ t: 'fingerprint', v: 0, fp: 'first' }))
      await side.send('a', JSON.stringify({ t: 'fingerprint', v: 0, fp: 'second' }))
      await side.settle()
      await side.send('b', JSON.stringify({ t: 'fingerprint', v: 2, fp: 'ahead' }))
      await side.settle()
      await join(side, 'c', principal('c'))
      await side.send('c', JSON.stringify({ t: 'fingerprint', v: 1, fp: 'different' }))
      await side.settle()
      await join(side, 'after', principal('after'))
    })
  })

  it('limits: a text frame past maxChangeBytes and catch-up in pages', async () => {
    await compare(
      async (side) => {
        await join(side, 'a', principal('a'))
        for (let seq = 1; seq <= 5; seq++) {
          await side.send('a', submit(seq, seq - 1, [seq]))
          await side.settle()
        }
        await join(side, 'b', principal('b'))
        await side.send('b', submit(1, 5, ['x'.repeat(300)]))
        await side.settle()
      },
      {
        js: { maxChangeBytes: 300, catchUpPage: 2 },
        rust: ['--max-change-bytes', '300', '--catch-up-page', '2'],
      },
    )
  })

  it('ops are written back as JSON.stringify writes them', async () => {
    const texts = [
      '[1.0,1e21,1e-7,0.000001,-0,5e-324,1.7976931348623157e308,1e400,9007199254740993,123456789012345678901234]',
      '[{"b":1,"2":2,"a":3,"1":4,"01":5,"4294967295":6,"4294967294":7}]',
      '[{"a":1,"b":2,"a":3},{"__proto__":{"x":1}},{}]',
      '["\\u0041\\/\\b\\f\\n\\r\\t\\u001F\\u007f\\u2028","\\ud83d\\ude00","\\ud800","a\\udc00b","\\ud800\\ud800\\udc00","é한😀"]',
      '[ [ ] , { } , [ [ null , true , false ] ] ]',
    ]
    await compare(async (side) => {
      await join(side, 'a', principal('a'))
      await join(side, 'b', principal('b'))
      for (const [i, ops] of texts.entries()) {
        await side.send('a', `{"t":"submit","seq":${i + 1},"base":${i},"ops":${ops}}`)
        await side.settle()
      }
      await join(side, 'late', principal('late'))
    })
  })
})
