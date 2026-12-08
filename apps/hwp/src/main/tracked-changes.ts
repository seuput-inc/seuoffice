import type * as CFB from 'cfb'
import { readCompoundFile } from '@seuoffice/compound-file'
import {
  FILE_HEADER,
  SECTION,
  findEntry,
  openHwp,
  sectionCount,
  toBuffer,
  writeContainer,
} from './hwp5-file'
import type { OpenedHwp } from './hwp5-file'

const SIGNATURE = 'HWP Document File'
/** FileHeader property: the document keeps a record of changes */
const TRACKED = 0x4000
const VIEW_TEXT = /\/ViewText\//i

/** A directory entry with its links to its siblings and first child, which cfb's types leave out. */
type LinkedEntry = CFB.CFB$Entry & { L: number; R: number; C: number }

/** Whether an already-parsed container is an HWP file with tracked changes; returns its header copy when so. */
export function trackedHeaderOf(cfb: CFB.CFB$Container): Buffer | null {
  const header = findEntry(cfb, FILE_HEADER)
  if (!header?.content || header.content.length < 40) return null
  const view = toBuffer(header.content)
  if (view.toString('latin1', 0, SIGNATURE.length) !== SIGNATURE) return null
  if ((view.readUInt32LE(36) & TRACKED) === 0) return null
  if (!cfb.FullPaths.some((path) => VIEW_TEXT.test(path))) return null
  return Buffer.from(view)
}

/** The file's header and container when it is an HWP file with tracked changes, else null. */
function trackedContainer(file: Uint8Array): { cfb: CFB.CFB$Container; header: Buffer } | null {
  const cfb = readCompoundFile(file)
  const header = trackedHeaderOf(cfb)
  return header ? { cfb, header } : null
}

/**
 * `tracked`: the header says so and the second copy of the body (`ViewText`) Hangul keeps
 * for tracked changes is there. `none`: the container was read and they are not.
 * `unreadable`: the container could not be read here (the compound-file gate refuses it, or
 * the bytes are no compound file at all), so nothing is known of the file: not `none`.
 */
export type TrackedChanges = 'none' | 'tracked' | 'unreadable'

/** What an HWP file says of tracked changes. Never throws. */
export function trackedChangesOf(file: Uint8Array): TrackedChanges {
  try {
    return trackedContainer(file) ? 'tracked' : 'none'
  } catch {
    return 'unreadable'
  }
}

/**
 * Strips `ViewText` and the tracked-changes flag from an already-parsed container, returning
 * both the rewritten bytes and the verified `OpenedHwp` handle so callers avoid re-parsing.
 */
export function stripTrackedFromContainer(
  cfb: CFB.CFB$Container,
  header: Buffer,
): { bytes: Uint8Array; opened: OpenedHwp } | null {
  try {
    const bodies = new Map<string, Buffer>()
    for (let index = 0; ; index++) {
      const entry = findEntry(cfb, SECTION(index))
      if (!entry?.content) break
      bodies.set(SECTION(index), toBuffer(entry.content))
    }
    if (bodies.size === 0) return null
    // the copy's storage and its streams are taken out of the directory as they are: the
    // library's own delete puts a marker stream of its own into the file, which
    // writeContainer then cannot keep out. The links between entries were read from the
    // file and point past what is left; marked unknown, the library builds them anew
    for (let index = cfb.FullPaths.length - 1; index >= 0; index--) {
      if (VIEW_TEXT.test(cfb.FullPaths[index]!)) {
        cfb.FullPaths.splice(index, 1)
        cfb.FileIndex.splice(index, 1)
      }
    }
    for (const entry of cfb.FileIndex as LinkedEntry[]) entry.L = entry.R = entry.C = Number.NaN
    header.writeUInt32LE((header.readUInt32LE(36) & ~TRACKED) >>> 0, 36)
    const headerEntry = findEntry(cfb, FILE_HEADER)!
    headerEntry.content = header
    const written = writeContainer(cfb)
    // read back: a plain HWP file (no second copy, not encrypted), the body as it was
    const check = openHwp(written)
    if (!check || sectionCount(check) !== bodies.size) return null
    for (const [path, body] of bodies) {
      const entry = findEntry(check.cfb, path)
      if (!entry?.content || !toBuffer(entry.content).equals(body)) return null
    }
    return {
      bytes: new Uint8Array(written.buffer, written.byteOffset, written.byteLength),
      opened: check,
    }
  } catch {
    return null
  }
}

/**
 * The file as the editor is to get it: without the record of changes (decision 0025).
 *
 * Hangul keeps the document as it reads now in the body (`BodyText`) and the document with
 * every change still marked, deleted text included, in a second copy (`ViewText`). rhwp
 * 0.8.7 reads the second copy, as ordinary text, and writes neither it nor the record, so
 * an HWP it saves keeps the property without the copy and Hangul refuses it. Without the
 * copy and the property the engine reads the body, which Hangul draws the same, and what it
 * saves is a plain document Hangul opens: the text as it reads now, without the record.
 *
 * Null when the file has no tracked changes, or when the result is not a plain HWP file
 * whose body is the one the file had (an encrypted or distribution copy, for one). Never
 * throws.
 */
export function withoutTrackedChanges(file: Uint8Array): Uint8Array | null {
  try {
    const tracked = trackedContainer(file)
    if (!tracked) return null
    return stripTrackedFromContainer(tracked.cfb, tracked.header)?.bytes ?? null
  } catch {
    return null
  }
}
