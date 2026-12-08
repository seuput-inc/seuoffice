import { createHash } from 'node:crypto'
import {
  CTRL_HEADER,
  PARA_TEXT,
  SECTION,
  openHwp,
  recordsOf,
  rewriteStreams,
  sectionCount,
  streamOf,
} from './hwp5-file'
import type { HwpRecord, OpenedHwp } from './hwp5-file'

/**
 * Some fields Hangul writes with the kind "unknown" in their control record and the real
 * kind only in the character that opens the field in the text: a memo's field says `%%me`
 * there (others seen: `%%*d`, `%sig`). rhwp 0.8.7 writes that character with the control
 * record's kind, and Hangul then no longer reads the field as a memo: the text around it
 * runs together (decision 0026). So the kinds of the opened file are kept, by the content
 * of the field's control record, and written back into the saved one.
 */

/** A field's control: its id, four characters, read as a little-endian number. */
const UNKNOWN_FIELD = 0x25756e6b // '%unk'
const FIELD_BEGIN = 3
/** Bitmask of paragraph text characters that take eight code units (a control and its data). */
const LONG_CHAR_MASK =
  (1 << 1) |
  (1 << 2) |
  (1 << 3) |
  (1 << 4) |
  (1 << 5) |
  (1 << 6) |
  (1 << 7) |
  (1 << 8) |
  (1 << 9) |
  (1 << 11) |
  (1 << 12) |
  (1 << 14) |
  (1 << 15) |
  (1 << 16) |
  (1 << 17) |
  (1 << 18) |
  (1 << 19) |
  (1 << 20) |
  (1 << 21) |
  (1 << 22) |
  (1 << 23)
/** Bitmask of the long characters that have a control record of their own, in the same order. */
const EXTENDED_CHAR_MASK =
  (1 << 1) |
  (1 << 2) |
  (1 << 3) |
  (1 << 11) |
  (1 << 12) |
  (1 << 14) |
  (1 << 15) |
  (1 << 16) |
  (1 << 17) |
  (1 << 18) |
  (1 << 21) |
  (1 << 22) |
  (1 << 23)

/** By digest of the field's control record: the kind its opening character had. */
export type FieldKinds = Map<string, number>

interface FieldBegin {
  /** where the kind is in the section stream */
  at: number
  kind: number
  control: HwpRecord
}

/** The field-opening characters of an unknown-kind field, with their control records. */
function unknownFieldsIn(data: Buffer, records: HwpRecord[]): FieldBegin[] {
  const out: FieldBegin[] = []
  for (let index = 0; index < records.length; index++) {
    const text = records[index]!
    if (text.tag !== PARA_TEXT) continue
    // Collect controls lazily: most paragraphs have no FIELD_BEGIN at all.
    let controls: HwpRecord[] | null = null
    let at = text.body
    let nth = 0
    while (at + 1 < text.end) {
      const unit = data.readUInt16LE(at)
      if (unit < 32 && (LONG_CHAR_MASK & (1 << unit)) !== 0) {
        if (at + 16 > text.end) break
        if ((EXTENDED_CHAR_MASK & (1 << unit)) !== 0) {
          const extIdx = nth++
          if (unit === FIELD_BEGIN) {
            if (controls === null) {
              controls = []
              for (let j = index + 1; j < records.length && records[j]!.level >= text.level; j++) {
                if (records[j]!.level === text.level && records[j]!.tag === CTRL_HEADER) {
                  controls.push(records[j]!)
                }
              }
            }
            const control = controls[extIdx]
            if (
              control &&
              control.end - control.body >= 4 &&
              data.readUInt32LE(control.body) === UNKNOWN_FIELD
            ) {
              out.push({ at: at + 2, kind: data.readUInt32LE(at + 2), control })
            }
          }
        }
        at += 16
      } else {
        at += 2
      }
    }
  }
  return out
}

const digestOf = (data: Buffer, control: HwpRecord): string =>
  createHash('sha1').update(data.subarray(control.body, control.end)).digest('hex')

/** Scan a single already-inflated section stream into `kinds`. */
export function scanFieldKindsInSection(
  data: Buffer,
  records: HwpRecord[],
  kinds: FieldKinds,
  includeUnknown = true,
): void {
  for (const field of unknownFieldsIn(data, records)) {
    if (!includeUnknown && field.kind === UNKNOWN_FIELD) continue
    const digest = digestOf(data, field.control)
    if (includeUnknown && kinds.has(digest) && kinds.get(digest) !== field.kind)
      throw new Error('conflicting HWP field kinds')
    kinds.set(digest, field.kind)
  }
}

/**
 * Patch unknown-kind fields in a single section stream. Returns `null` when nothing in
 * this section needed updating (avoiding any buffer copy).
 */
export function patchFieldKindsInSection(
  stream: Buffer,
  records: HwpRecord[],
  kept: FieldKinds,
): { data: Buffer; restored: number } | null {
  const fields = unknownFieldsIn(stream, records)
  if (fields.length === 0) return null
  let data: Buffer | null = null
  let restored = 0
  for (const field of fields) {
    if (field.kind !== UNKNOWN_FIELD) continue
    const kind = kept.get(digestOf(stream, field.control))
    if (kind === undefined || kind === field.kind) continue
    data ??= Buffer.from(stream)
    data.writeUInt32LE(kind, field.at)
    restored += 1
  }
  return data ? { data, restored } : null
}

/**
 * The kinds the opened file gives its unknown-kind fields in the text, where that is not
 * "unknown"; null when it has none (the common case) or cannot be read here. Never throws.
 */
export function fieldKindsOf(file: Uint8Array): FieldKinds | null {
  try {
    const opened = openHwp(file)
    if (!opened) return null
    const kinds = scanFieldKinds(opened, false)
    return kinds.size > 0 ? kinds : null
  } catch {
    return null
  }
}

/** History also needs surviving fields whose opening character lost its kind. */
export function scanFieldKinds(opened: OpenedHwp, includeUnknown = true): FieldKinds {
  const kinds: FieldKinds = new Map()
  const count = sectionCount(opened)
  for (let sec = 0; sec < count; sec++) {
    const data = streamOf(opened, SECTION(sec))
    const records = data ? recordsOf(data) : null
    if (!data || !records) throw new Error('unreadable HWP fields')
    scanFieldKindsInSection(data, records, kinds, includeUnknown)
  }
  return kinds
}

/**
 * The saved bytes with the kept kinds written back into the fields the engine wrote as
 * "unknown", each found by the content of its control record; fields without a kept kind
 * stay as written. The saved bytes come back untouched when there is nothing to write or the
 * result cannot be read back as meant. Never throws: a save does not fail on this.
 */
export function restoreFieldKinds(
  saved: Uint8Array,
  kept: FieldKinds,
): { bytes: Uint8Array; restored: number } {
  try {
    const opened = openHwp(saved)
    if (!opened) return { bytes: saved, restored: 0 }
    const changed = new Map<string, Buffer>()
    let restored = 0
    const count = sectionCount(opened)
    for (let sec = 0; sec < count; sec++) {
      const stream = streamOf(opened, SECTION(sec))
      const records = stream ? recordsOf(stream) : null
      if (!stream || !records) return { bytes: saved, restored: 0 }
      const patched = patchFieldKindsInSection(stream, records, kept)
      if (patched) {
        restored += patched.restored
        changed.set(SECTION(sec), patched.data)
      }
    }
    if (changed.size === 0) return { bytes: saved, restored: 0 }
    const written = rewriteStreams(opened, changed)
    return written
      ? {
          bytes: new Uint8Array(written.buffer, written.byteOffset, written.byteLength),
          restored,
        }
      : { bytes: saved, restored: 0 }
  } catch {
    return { bytes: saved, restored: 0 }
  }
}
