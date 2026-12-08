import { readCompoundFile } from '@seuoffice/compound-file'
import {
  SECTION,
  openHwp,
  openHwpFromContainer,
  recordsOf,
  rewriteStreams,
  sectionCount,
  streamOf,
} from './hwp5-file'
import type { OpenedHwp } from './hwp5-file'
import { patchFieldKindsInSection, restoreFieldKinds, scanFieldKindsInSection } from './field-kinds'
import type { FieldKinds } from './field-kinds'
import { bytesMatchFormat } from './save-plan'
import { planSectionTailsRestore, restoreSectionTails, scanSectionTails } from './section-tails'
import type { ParsedHwpSection, RestoreSkip, SectionTails } from './section-tails'
import { patchHwpTabsInSections, writeTabWidths } from './tab-widths'
import { stripTrackedFromContainer, trackedHeaderOf } from './tracked-changes'
import type { HwpFormat, MeasuredTab } from '../shared/ipc'

/**
 * What a save corrects against the file the view opened: kept when the file is
 * read (section tails and field kinds of an `.hwp`), applied to what the engine
 * exports.
 */
export interface SaveBase {
  tails?: SectionTails | undefined
  kinds?: FieldKinds | undefined
}

export interface SaveFixResult {
  bytes: Uint8Array
  /** why master pages or memos of the opened file could not be carried over */
  tailsSkipped?: RestoreSkip
}

export interface PreparedHwpOpen {
  bytes: Uint8Array
  trackingDropped: boolean
  tracked: boolean
  unverified: boolean
  base: SaveBase
}

function makeSectionCache(opened: OpenedHwp): {
  readSectionBytes: (index: number) => Buffer | null
  readSection: (index: number) => ParsedHwpSection | null
  setSection: (index: number, data: Buffer, records: ParsedHwpSection['records']) => void
} {
  const rawCache = new Map<number, Buffer | null>()
  const parsedCache = new Map<number, ParsedHwpSection | null>()
  const readSectionBytes = (index: number): Buffer | null => {
    if (rawCache.has(index)) return rawCache.get(index)!
    const data = streamOf(opened, SECTION(index))
    rawCache.set(index, data)
    return data
  }
  const readSection = (index: number): ParsedHwpSection | null => {
    if (parsedCache.has(index)) return parsedCache.get(index)!
    const data = readSectionBytes(index)
    const records = data ? recordsOf(data) : null
    const entry = data && records ? { data, records } : null
    parsedCache.set(index, entry)
    return entry
  }
  const setSection = (index: number, data: Buffer, records: ParsedHwpSection['records']): void => {
    rawCache.set(index, data)
    parsedCache.set(index, { data, records })
  }
  return { readSectionBytes, readSection, setSection }
}

/**
 * Single-pass HWP 5 inspection for open (used by both desktop `hwp-main.ts` and web
 * `open-hwp.ts`): reads the compound file once, strips tracked changes if present (reusing
 * the verified container), and scans section tails and field kinds over one shared section
 * inflation pass.
 */
export function prepareOpenedHwp(input: Uint8Array, collectBase: boolean): PreparedHwpOpen {
  if (!bytesMatchFormat(input, 'hwp')) {
    return {
      bytes: input,
      trackingDropped: false,
      tracked: false,
      unverified: false,
      base: {},
    }
  }
  const base: SaveBase = collectBase ? { tails: undefined, kinds: undefined } : {}
  let cfb: OpenedHwp['cfb']
  try {
    cfb = readCompoundFile(input)
  } catch {
    return {
      bytes: input,
      trackingDropped: false,
      tracked: false,
      unverified: true,
      base,
    }
  }
  let bytes = input
  let trackingDropped = false
  let tracked = false
  let opened: OpenedHwp | null = null
  const trackedHeader = trackedHeaderOf(cfb)
  if (trackedHeader) {
    // the editor gets the document as it reads now; one that cannot be had is not saved
    const stripped = stripTrackedFromContainer(cfb, trackedHeader)
    if (stripped) {
      bytes = stripped.bytes
      trackingDropped = true
      opened = stripped.opened
    } else {
      tracked = true
    }
  } else {
    opened = openHwpFromContainer(cfb)
  }
  if (collectBase && opened) {
    const { readSection } = makeSectionCache(opened)
    try {
      base.tails = scanSectionTails(opened, false, readSection) ?? undefined
    } catch {
      // best-effort: opening does not fail when a tail cannot be scanned
    }
    try {
      const kinds: FieldKinds = new Map()
      const count = sectionCount(opened)
      for (let sec = 0; sec < count; sec++) {
        const parsed = readSection(sec)
        if (!parsed) throw new Error('unreadable HWP fields')
        scanFieldKindsInSection(parsed.data, parsed.records, kinds, false)
      }
      base.kinds = kinds.size > 0 ? kinds : undefined
    } catch {
      // best-effort: opening does not fail when field kinds cannot be scanned
    }
  }
  return { bytes, trackingDropped, tracked, unverified: false, base }
}

/** Sequential fallback preserving exact per-step isolation when fused rewrite verification fails. */
function applySaveFixesSequential(
  data: Uint8Array,
  format: HwpFormat,
  tabs: readonly MeasuredTab[] | undefined,
  base: SaveBase,
): SaveFixResult {
  let bytes = data
  if (tabs && tabs.length > 0) {
    bytes = writeTabWidths(bytes, format, tabs as MeasuredTab[]).bytes
  }
  const kinds = format === 'hwp' ? base.kinds : undefined
  if (kinds) bytes = restoreFieldKinds(bytes, kinds).bytes
  const tails = format === 'hwp' ? base.tails : undefined
  if (tails) {
    const result = restoreSectionTails(bytes, tails)
    if (result.skipped) return { bytes: result.bytes, tailsSkipped: result.skipped }
    bytes = result.bytes
  }
  return { bytes }
}

/**
 * The corrections a save makes to the engine's bytes before they are written, in
 * their order: tabs, field kinds, section tails (see AGENTS.md). Both the save and
 * the recovery copy go through here, so a copy holds the bytes a save at that
 * moment would have written.
 *
 * For `.hwp`, all three steps share one CFB parse, one section inflation pass, and
 * one container rewrite + verification instead of repeating container I/O per step.
 */
export function applySaveFixes(
  data: Uint8Array,
  format: HwpFormat,
  tabs: readonly MeasuredTab[] | undefined,
  base: SaveBase,
): SaveFixResult {
  const hasTabs = Boolean(tabs && tabs.length > 0)
  if (format !== 'hwp') {
    return hasTabs ? { bytes: writeTabWidths(data, format, tabs!).bytes } : { bytes: data }
  }
  const kinds = base.kinds
  const tails = base.tails
  if (!hasTabs && !kinds && !tails) return { bytes: data }

  let opened: OpenedHwp | null
  try {
    opened = openHwp(data)
  } catch {
    opened = null
  }
  if (!opened) {
    return tails ? { bytes: data, tailsSkipped: 'unreadable' } : { bytes: data }
  }

  const count = sectionCount(opened)
  const { readSectionBytes, readSection, setSection } = makeSectionCache(opened)
  const changed = new Map<number, Buffer>()

  // 1. tabs: in-place 6-byte writes inside PARA_TEXT keep record offsets unchanged
  if (hasTabs) {
    try {
      const patched = patchHwpTabsInSections(count, readSection, tabs!)
      if (patched && patched.changed.size > 0) {
        for (const [sec, buf] of patched.changed) {
          const parsed = readSection(sec)
          if (parsed) setSection(sec, buf, parsed.records)
          changed.set(sec, buf)
        }
      }
    } catch {
      // tabs never fail a save
    }
  }

  // 2. field kinds: in-place 4-byte writes inside PARA_TEXT keep record offsets unchanged
  if (kinds) {
    try {
      const stepUpdates = new Map<number, { data: Buffer; records: ParsedHwpSection['records'] }>()
      let readable = true
      for (let sec = 0; sec < count; sec++) {
        const parsed = readSection(sec)
        if (!parsed) {
          readable = false
          break
        }
        const patched = patchFieldKindsInSection(parsed.data, parsed.records, kinds)
        if (patched) stepUpdates.set(sec, { data: patched.data, records: parsed.records })
      }
      if (readable) {
        for (const [sec, entry] of stepUpdates) {
          setSection(sec, entry.data, entry.records)
          changed.set(sec, entry.data)
        }
      }
    } catch {
      // field kinds never fail a save
    }
  }

  // 3. section tails and equation captions
  let tailsSkipped: RestoreSkip | undefined
  if (tails) {
    try {
      const plan = planSectionTailsRestore(opened, tails, readSection, readSectionBytes)
      if (!plan.ok) {
        tailsSkipped = plan.skipped
      } else {
        for (const { index, data: next } of plan.due) changed.set(index, next)
      }
    } catch {
      tailsSkipped = 'unreadable'
    }
  }

  if (changed.size === 0) {
    return tailsSkipped ? { bytes: data, tailsSkipped } : { bytes: data }
  }

  try {
    const streamUpdates = new Map<string, Buffer>()
    for (const [sec, buf] of changed) streamUpdates.set(SECTION(sec), buf)
    const written = rewriteStreams(opened, streamUpdates)
    if (written) {
      return {
        bytes: new Uint8Array(written.buffer, written.byteOffset, written.byteLength),
        ...(tailsSkipped ? { tailsSkipped } : {}),
      }
    }
  } catch {
    // fall through to sequential isolation fallback
  }
  return applySaveFixesSequential(data, format, tabs, base)
}
