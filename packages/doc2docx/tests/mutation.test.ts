import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import * as CFB from 'cfb'
import { describe, expect, it } from 'vitest'
import { LegacyDocError, convertLegacyDocToDocx } from '../src/index'
import { fixtureBytes } from './helpers/fixtures'
import {
  SYNTHETIC_TEXT_OFFSET,
  buildSyntheticDoc,
  encodeChpxFkp,
  encodePapxFkp,
} from './helpers/synthetic-doc'

/**
 * Mutation validation: a truncated or randomly corrupted .doc must either be
 * read or fail with LegacyDocError. A raw RangeError/TypeError (or a hang)
 * escaping the reader is a bug, because the import UI can only act on the
 * documented codes.
 */

/** deterministic LCG so a failure is reproducible from the seed alone */
function seededRandom(seed: number): () => number {
  let state = seed >>> 0
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0
    return state / 0x100000000
  }
}

/** the data streams of a fixture, without cfb's producer marker */
function streamsOf(bytes: Uint8Array): Array<[string, Uint8Array]> {
  const container = CFB.read(bytes, { type: 'buffer' })
  const streams: Array<[string, Uint8Array]> = []
  container.FullPaths.forEach((path, index) => {
    const entry = container.FileIndex[index]
    if (!entry || entry.type !== 2) return
    const name = path.startsWith('Root Entry/')
      ? path.slice('Root Entry/'.length)
      : path.replace(/^\/+/, '')
    if (!name || name.startsWith('\u0001')) return
    streams.push([name, new Uint8Array(entry.content as ArrayLike<number>)])
  })
  return streams
}

/** rebuild the container with one FIB byte flipped (positions 0-63 cover FibBase + FibRgW97) */
function flipFibByte(bytes: Uint8Array, position: number, xor: number): Uint8Array {
  const streams = streamsOf(bytes)
  const word = streams.find(([name]) => name === 'WordDocument')
  if (!word) throw new Error('fixture has no WordDocument stream')
  word[1][position] = (word[1][position] ?? 0) ^ xor
  const container = CFB.utils.cfb_new()
  for (const [name, content] of streams) CFB.utils.cfb_add(container, name, Array.from(content))
  return new Uint8Array(CFB.write(container, { type: 'buffer', fileType: 'cfb' }) as Uint8Array)
}

describe('mutation validation: stage-3a docx writer', () => {
  it('formatting.doc: corrupted inputs through convertLegacyDocToDocx yield a docx or a LegacyDocError', async () => {
    const bytes = fixtureBytes('formatting')
    const random = seededRandom(0x3a0c_0001)
    const outcomes = { docx: 0, rejected: 0 }
    for (let index = 0; index < 24; index++) {
      let mutated: Uint8Array
      switch (index % 3) {
        case 0:
          mutated = bytes.slice(0, Math.floor(random() * bytes.length))
          break
        case 1: {
          mutated = bytes.slice()
          const position = Math.floor(random() * Math.min(512, mutated.length))
          mutated[position] = (mutated[position] ?? 0) ^ (1 + Math.floor(random() * 255))
          break
        }
        default:
          mutated = flipFibByte(bytes, Math.floor(random() * 64), 1 + Math.floor(random() * 255))
      }
      try {
        const { docx, warnings } = await convertLegacyDocToDocx(mutated)
        expect(docx).toBeInstanceOf(Uint8Array)
        expect(docx.length).toBeGreaterThan(0)
        // a .docx is a ZIP: check the local file header magic
        expect([...docx.slice(0, 4)]).toEqual([0x50, 0x4b, 0x03, 0x04])
        expect(Array.isArray(warnings)).toBe(true)
        outcomes.docx++
      } catch (error) {
        expect(error).toBeInstanceOf(LegacyDocError)
        outcomes.rejected++
      }
    }
    expect(outcomes.docx + outcomes.rejected).toBe(24)
    expect(outcomes.rejected).toBeGreaterThan(0)
  })

  it('synthetic FKP documents: corrupted inputs through the writer stay within the LegacyDocError contract', async () => {
    const bytes = buildSyntheticDoc({
      pieces: [{ text: 'bold and plain\rsecond\r' }],
      chpxFkpPages: [
        encodeChpxFkp([
          {
            fcStart: SYNTHETIC_TEXT_OFFSET,
            fcEnd: SYNTHETIC_TEXT_OFFSET + 15 * 2,
            grpprl: Uint8Array.from([0x35, 0x08, 1]),
          },
        ]),
      ],
      papxFkpPages: [
        encodePapxFkp([
          {
            fcStart: SYNTHETIC_TEXT_OFFSET,
            fcEnd: SYNTHETIC_TEXT_OFFSET + 15 * 2,
            grpprl: Uint8Array.from([0x06, 0x24, 1]),
          },
        ]),
      ],
    })
    const random = seededRandom(0x3a0c_0002)
    const outcomes = { docx: 0, rejected: 0 }
    for (let index = 0; index < 18; index++) {
      const mutated = bytes.slice()
      const position = Math.floor(random() * Math.min(600, mutated.length))
      mutated[position] = (mutated[position] ?? 0) ^ (1 + Math.floor(random() * 255))
      try {
        const { docx } = await convertLegacyDocToDocx(mutated)
        expect(docx.length).toBeGreaterThan(0)
        outcomes.docx++
      } catch (error) {
        expect(error).toBeInstanceOf(LegacyDocError)
        outcomes.rejected++
      }
    }
    expect(outcomes.docx + outcomes.rejected).toBe(18)
  })
})

describe('mutation validation: stage-3b stylesheet resolution', () => {
  it('converts styles.doc into a docx after the loops', async () => {
    const { docx, warnings } = await convertLegacyDocToDocx(fixtureBytes('styles'))
    expect(docx.length).toBeGreaterThan(1000)
    expect(warnings.some((warning) => warning.includes('styles are not resolved'))).toBe(false)
  })
})

describe('mutation validation: stage-3c-1 sections and headers', () => {
  it('keeps converting both fixtures after the loops', async () => {
    for (const name of ['page-setup', 'header-footer'] as const) {
      const { docx } = await convertLegacyDocToDocx(fixtureBytes(name))
      expect(docx.length).toBeGreaterThan(1000)
    }
  })
})

describe('mutation validation: stage-3c-2 tables', () => {
  function tableFixture(name: string): Uint8Array {
    return new Uint8Array(
      readFileSync(fileURLToPath(new URL('./fixtures/' + name, import.meta.url))),
    )
  }

  it('table.doc and rich.doc: file-level flips through conversion stay within the contract', async () => {
    for (const name of ['table.doc', 'rich.doc']) {
      const bytes = tableFixture(name)
      const random = seededRandom(0x3c20_0003 ^ name.length)
      const outcomes = { docx: 0, rejected: 0 }
      for (let index = 0; index < 12; index++) {
        let mutated: Uint8Array
        if (index % 2 === 0) mutated = bytes.slice(0, Math.floor(random() * bytes.length))
        else {
          mutated = bytes.slice()
          const position = Math.floor(random() * Math.min(512, mutated.length))
          mutated[position] = (mutated[position] ?? 0) ^ (1 + Math.floor(random() * 255))
        }
        try {
          const { docx } = await convertLegacyDocToDocx(mutated)
          expect(docx.length).toBeGreaterThan(1000)
          outcomes.docx++
        } catch (error) {
          expect(error).toBeInstanceOf(LegacyDocError)
          outcomes.rejected++
        }
      }
      expect(outcomes.docx + outcomes.rejected).toBe(12)
    }
  })
})

describe('mutation validation: stage-3c-3 pictures', () => {
  function imageFixture(name: string): Uint8Array {
    return new Uint8Array(
      readFileSync(fileURLToPath(new URL('./fixtures/' + name, import.meta.url))),
    )
  }

  it('image.doc: file-level flips through conversion stay within the contract', async () => {
    const bytes = imageFixture('image.doc')
    const random = seededRandom(0x3c30_0002)
    const outcomes = { docx: 0, rejected: 0 }
    for (let index = 0; index < 12; index++) {
      let mutated: Uint8Array
      if (index % 2 === 0) mutated = bytes.slice(0, Math.floor(random() * bytes.length))
      else {
        mutated = bytes.slice()
        const position = Math.floor(random() * Math.min(512, mutated.length))
        mutated[position] = (mutated[position] ?? 0) ^ (1 + Math.floor(random() * 255))
      }
      try {
        const { docx } = await convertLegacyDocToDocx(mutated)
        expect(docx.length).toBeGreaterThan(1000)
        outcomes.docx++
      } catch (error) {
        expect(error).toBeInstanceOf(LegacyDocError)
        outcomes.rejected++
      }
    }
    expect(outcomes.docx + outcomes.rejected).toBe(12)
  })
})

describe('mutation validation: stage-3c-4 lists and fields', () => {
  function stageFixture(name: string): Uint8Array {
    return new Uint8Array(
      readFileSync(fileURLToPath(new URL('./fixtures/' + name, import.meta.url))),
    )
  }

  it('lists-link.doc and rich.doc: file-level flips through conversion stay within the contract', async () => {
    for (const name of ['lists-link.doc', 'rich.doc']) {
      const bytes = stageFixture(name)
      const random = seededRandom(0x3c40_0002 ^ name.length)
      const outcomes = { docx: 0, rejected: 0 }
      for (let index = 0; index < 10; index++) {
        let mutated: Uint8Array
        if (index % 2 === 0) mutated = bytes.slice(0, Math.floor(random() * bytes.length))
        else {
          mutated = bytes.slice()
          const position = Math.floor(random() * Math.min(512, mutated.length))
          mutated[position] = (mutated[position] ?? 0) ^ (1 + Math.floor(random() * 255))
        }
        try {
          const { docx } = await convertLegacyDocToDocx(mutated)
          expect(docx.length).toBeGreaterThan(1000)
          outcomes.docx++
        } catch (error) {
          expect(error).toBeInstanceOf(LegacyDocError)
          outcomes.rejected++
        }
      }
      expect(outcomes.docx + outcomes.rejected).toBe(10)
    }
  })
})
