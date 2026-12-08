/**
 * Equivalence and fallback tests for single-pass HWP5 open inspection (`prepareOpenedHwp`),
 * fused save fixes (`applySaveFixes`), and batched tab measurement (`measureTabBatch`).
 */
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { deflateRawSync } from 'node:zlib'
import { beforeAll, describe, expect, it } from 'vitest'
import * as CFB from 'cfb'
import init, { HwpDocument } from '@rhwp/core'
import { fieldKindsOf, restoreFieldKinds } from '../src/main/field-kinds'
import { SECTION, openHwp, recordsOf, streamOf, writeContainer } from '../src/main/hwp5-file'
import { applySaveFixes, prepareOpenedHwp } from '../src/main/save-fixes'
import { restoreSectionTails, sectionTailsOf } from '../src/main/section-tails'
import { newTabsOf, writeTabWidths } from '../src/main/tab-widths'
import { trackedChangesOf, withoutTrackedChanges } from '../src/main/tracked-changes'
import { measureTab, measureTabBatch } from '../studio-plugin/measure-tab.mjs'

const require = createRequire(import.meta.url)

beforeAll(async () => {
  const wasm = join(dirname(require.resolve('@rhwp/core')), 'rhwp_bg.wasm')
  await init({ module_or_path: readFileSync(wasm) })
})

const memoSource = new Uint8Array(readFileSync(join(__dirname, 'fixtures', 'memo-source.hwp')))

/** Builds a synthetic multi-section HWP5 where tabs, field kinds, and section tails all apply. */
function buildCombinedFixture(): {
  opened: Uint8Array
  engineSaved: Uint8Array
  tracked: Uint8Array
} {
  const base = openHwp(memoSource)!
  const doc = HwpDocument.createEmpty()
  doc.createBlankDocument()
  doc.insertText(0, 0, 0, 'First\tSecond\tThird')
  doc.splitParagraph(0, 0, doc.getParagraphLength(0, 0))
  doc.insertText(0, 1, 0, 'Row\tVal')
  const tabbed = doc.exportHwp()
  doc.free()

  const cfb = openHwp(tabbed)!.cfb
  const secTab = CFB.find(cfb, SECTION(0))!.content as Uint8Array
  CFB.utils.cfb_add(cfb, SECTION(1), Buffer.from(secTab))
  const memoSec0 = Buffer.from(CFB.find(base.cfb, SECTION(0))!.content as Uint8Array)
  const memoDocInfo = Buffer.from(CFB.find(base.cfb, '/DocInfo')!.content as Uint8Array)
  const s0 = CFB.find(cfb, SECTION(0))!
  s0.content = memoSec0
  s0.size = memoSec0.length
  const di = CFB.find(cfb, '/DocInfo')!
  di.content = memoDocInfo
  di.size = memoDocInfo.length
  const openedBuf = writeContainer(cfb)
  const opened = new Uint8Array(openedBuf.buffer, openedBuf.byteOffset, openedBuf.byteLength)

  const trackedCfb = openHwp(opened)!.cfb
  const hdr = Buffer.from(CFB.find(trackedCfb, '/FileHeader')!.content as Uint8Array)
  hdr.writeUInt32LE((hdr.readUInt32LE(36) | 0x4000) >>> 0, 36)
  const hdrEntry = CFB.find(trackedCfb, '/FileHeader')!
  hdrEntry.content = hdr
  hdrEntry.size = hdr.length
  CFB.utils.cfb_add(trackedCfb, '/ViewText/Section0', Buffer.from(memoSec0))
  const trackedBuf = writeContainer(trackedCfb)
  const tracked = new Uint8Array(trackedBuf.buffer, trackedBuf.byteOffset, trackedBuf.byteLength)

  // Strip the memo tail and overwrite %%me with %unk in section 0 so all 3 save fixes fire.
  const savedCfb = openHwp(opened)!.cfb
  const s0Data = Buffer.from(streamOf(openHwp(opened)!, SECTION(0))!)
  const meBytes = Buffer.from([0x65, 0x6d, 0x25, 0x25])
  const unkBytes = Buffer.from([0x6b, 0x6e, 0x75, 0x25])
  for (let at = s0Data.indexOf(meBytes); at >= 0; at = s0Data.indexOf(meBytes, at + 4)) {
    unkBytes.copy(s0Data, at)
  }
  const recs = recordsOf(s0Data)!
  const memoList = recs.find((r) => r.tag === 93 && r.level === 1)
  const trimmed = memoList ? s0Data.subarray(0, memoList.start) : s0Data
  const deflated = deflateRawSync(trimmed)
  const savedS0 = CFB.find(savedCfb, SECTION(0))!
  savedS0.content = deflated
  savedS0.size = deflated.length
  const savedBuf = writeContainer(savedCfb)
  const engineSaved = new Uint8Array(savedBuf.buffer, savedBuf.byteOffset, savedBuf.byteLength)

  return { opened, engineSaved, tracked }
}

describe('single-pass open and fused HWP5 save fixes', () => {
  it('prepareOpenedHwp matches individual readers on plain, tracked, and unreadable inputs', () => {
    const { opened, tracked } = buildCombinedFixture()

    const plain = prepareOpenedHwp(opened, true)
    expect(plain.unverified).toBe(false)
    expect(plain.tracked).toBe(false)
    expect(plain.trackingDropped).toBe(false)
    expect(plain.bytes).toBe(opened)
    expect(plain.base.tails).toEqual(sectionTailsOf(opened))
    expect(plain.base.kinds).toEqual(fieldKindsOf(opened))

    const stripped = prepareOpenedHwp(tracked, true)
    expect(stripped.unverified).toBe(false)
    expect(stripped.tracked).toBe(false)
    expect(stripped.trackingDropped).toBe(true)
    const refStripped = withoutTrackedChanges(tracked)!
    expect(trackedChangesOf(tracked)).toBe('tracked')
    expect(stripped.base.tails).toEqual(sectionTailsOf(refStripped))
    expect(stripped.base.kinds).toEqual(fieldKindsOf(refStripped))

    // Truncated OLE2 header is unreadable -> unverified
    const broken = new Uint8Array(64)
    broken.set([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1])
    const bad = prepareOpenedHwp(broken, true)
    expect(bad.unverified).toBe(true)
    expect(bad.base).toEqual({ tails: undefined, kinds: undefined })
  })

  it('applySaveFixes matches sequential tabs -> field kinds -> section tails stream-for-stream', () => {
    const { opened, engineSaved } = buildCombinedFixture()
    const base = prepareOpenedHwp(opened, true).base
    expect(base.tails).toBeDefined()
    expect(base.kinds?.size).toBeGreaterThan(0)

    const spots = newTabsOf(engineSaved, 'hwp')
    expect(spots.length).toBeGreaterThan(0)
    const measured = spots.map((spot, idx) => ({
      ...spot,
      width: 3000 + idx * 100,
      type: 0,
      fill: 0,
    }))

    const fused = applySaveFixes(engineSaved, 'hwp', measured, base)
    expect(fused.tailsSkipped).toBeUndefined()

    const step1 = writeTabWidths(engineSaved, 'hwp', measured).bytes
    const step2 = restoreFieldKinds(step1, base.kinds!).bytes
    const step3 = restoreSectionTails(step2, base.tails!)
    expect(step3.skipped).toBeUndefined()

    const fusedOpen = openHwp(fused.bytes)!
    const seqOpen = openHwp(step3.bytes)!
    expect(streamOf(fusedOpen, SECTION(0))!.equals(streamOf(seqOpen, SECTION(0))!)).toBe(true)
    expect(streamOf(fusedOpen, SECTION(1))!.equals(streamOf(seqOpen, SECTION(1))!)).toBe(true)
    expect(newTabsOf(fused.bytes, 'hwp')).toEqual([])
  })

  it('preserves tab and field-kind fixes when section tails are skipped', () => {
    const { opened, engineSaved } = buildCombinedFixture()
    const base = prepareOpenedHwp(opened, true).base
    const spots = newTabsOf(engineSaved, 'hwp')
    const measured = spots.map((spot) => ({ ...spot, width: 4500, type: 0, fill: 0 }))

    // Force a section-count mismatch so tails skip with 'sections'.
    const badBase = {
      kinds: base.kinds,
      tails: { ...base.tails!, sections: 99 },
    }
    const result = applySaveFixes(engineSaved, 'hwp', measured, badBase)
    expect(result.tailsSkipped).toBe('sections')
    // Tabs and field kinds still landed despite tails skipping.
    expect(newTabsOf(result.bytes, 'hwp')).toEqual([])
    expect(fieldKindsOf(result.bytes)).toEqual(base.kinds)
  })
})

describe('batched tab measurement', () => {
  it('matches per-spot measureTab across multi-tab body and cell paragraphs', () => {
    const doc = HwpDocument.createEmpty()
    doc.createBlankDocument()
    doc.insertText(0, 0, 0, 'Alpha\tBeta\tGamma\tDelta')
    doc.splitParagraph(0, 0, doc.getParagraphLength(0, 0))
    doc.pasteHtml(0, 1, 0, '<table><tr><td>A\tB\tC</td><td>X\tY</td></tr></table>')
    const spots = newTabsOf(doc.exportHwp(), 'hwp')
    expect(spots.length).toBeGreaterThanOrEqual(4)
    const individual = spots.map((spot) => measureTab(doc, spot))
    const batched = measureTabBatch(doc, spots)
    expect(batched).toEqual(individual)
    doc.free()
  })
})
