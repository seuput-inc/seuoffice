import { deflateRawSync, inflateRawSync } from 'node:zlib'
import * as CFB from 'cfb'
import { hasOle2Signature, readCompoundFile } from '@seuoffice/compound-file'

/**
 * Reading and rewriting HWP 5 files (a compound file whose DocInfo and BodyText streams are
 * deflated lists of tagged records, as the public HWP 5.0 format describes them), for the
 * few things the module puts right in the bytes rhwp wrote (decisions 0024 and 0026).
 */

export const SECTION = (index: number): string => `/BodyText/Section${index}`
export const FILE_HEADER = '/FileHeader'
export const DOC_INFO = '/DocInfo'
export const SIGNATURE = 'HWP Document File'
/** FileHeader properties: the streams are deflated / encrypted / a distribution copy */
export const COMPRESSED = 0x1
export const ENCRYPTED = 0x2
export const DISTRIBUTION = 0x4
export const PARA_HEADER = 66
export const PARA_TEXT = 67
export const CTRL_HEADER = 71
export const LIST_HEADER = 72
/** A document has few sections; this only bounds the walk over a malformed container. */
export const MAX_SECTIONS = 4096
/**
 * The most a deflated stream may inflate to. The file alone decides how far its bytes
 * expand (zeros deflate about a thousand to one), so the size is not left to it. The value
 * is the one a part of an HWPX may inflate to (MAX_HWPX_PART_BYTES in @seuoffice/hwp2docx,
 * which this module does not depend on): the same section as XML, the longer of the two
 * forms. Sections and DocInfo hold text and formatting; pictures are streams of their own.
 */
export const MAX_STREAM_INFLATE_BYTES = 64 * 1024 * 1024

export interface HwpRecord {
  tag: number
  level: number
  start: number
  /** where its payload starts */
  body: number
  end: number
}

/** The records of a stream, or null when the bytes are not a whole list of records. */
export function recordsOf(data: Buffer, maxRecords = Infinity): HwpRecord[] | null {
  const out: HwpRecord[] = []
  let at = 0
  while (at < data.length) {
    if (at + 4 > data.length || out.length >= maxRecords) return null
    const start = at
    const word = data.readUInt32LE(at)
    let size = word >>> 20
    at += 4
    if (size === 0xfff) {
      if (at + 4 > data.length) return null
      size = data.readUInt32LE(at)
      at += 4
    }
    const body = at
    at += size
    if (at > data.length) return null
    out.push({ tag: word & 0x3ff, level: (word >>> 10) & 0x3ff, start, body, end: at })
  }
  return out
}

export interface OpenedHwp {
  cfb: CFB.CFB$Container
  compressed: boolean
}

/** Zero-copy view of a CFB entry's content when it is already a Buffer or Uint8Array. */
export function toBuffer(content: CFB.CFB$Blob | undefined | null): Buffer {
  if (!content) return Buffer.alloc(0)
  if (Buffer.isBuffer(content)) return content
  if (content instanceof Uint8Array) {
    return Buffer.from(content.buffer, content.byteOffset, content.byteLength)
  }
  return Buffer.from(content)
}

const entryIndexCache = new WeakMap<
  CFB.CFB$Container,
  { len: number; map: Map<string, CFB.CFB$Entry> }
>()

/** Normalized lowercase path lookup table for a container, built lazily once per container. */
function entryMapOf(cfb: CFB.CFB$Container): Map<string, CFB.CFB$Entry> {
  const cached = entryIndexCache.get(cfb)
  if (cached && cached.len === cfb.FullPaths.length) return cached.map
  const map = new Map<string, CFB.CFB$Entry>()
  const root = cfb.FullPaths[0] ?? ''
  for (let i = 0; i < cfb.FullPaths.length; i++) {
    const entry = cfb.FileIndex[i]
    if (!entry || entry.type === 0) continue
    const full = cfb.FullPaths[i]!
    const rel = `/${full.slice(root.length)}`
    map.set(rel.toLowerCase(), entry)
  }
  entryIndexCache.set(cfb, { len: cfb.FullPaths.length, map })
  return map
}

/** O(1) case-insensitive entry lookup matching `CFB.find` for normalized `/...` paths. */
export function findEntry(cfb: CFB.CFB$Container, path: string): CFB.CFB$Entry | null {
  const normalized = path.startsWith('/') ? path.toLowerCase() : `/${path.toLowerCase()}`
  return entryMapOf(cfb).get(normalized) ?? null
}

/**
 * Wrap an already-parsed compound file as a plain HWP 5 container, or null when it is not
 * one or has encrypted/distribution/ViewText streams.
 */
export function openHwpFromContainer(cfb: CFB.CFB$Container): OpenedHwp | null {
  const header = findEntry(cfb, FILE_HEADER)
  if (!header?.content || header.content.length < 40) return null
  const bytes = toBuffer(header.content)
  if (bytes.toString('latin1', 0, SIGNATURE.length) !== SIGNATURE) return null
  const flags = bytes.readUInt32LE(36)
  if (flags & (ENCRYPTED | DISTRIBUTION)) return null
  // a second copy of the body for viewing: which copy the engine reads is not known here
  if (cfb.FullPaths.some((path) => /\/ViewText\//i.test(path))) return null
  return { cfb, compressed: (flags & COMPRESSED) !== 0 }
}

/**
 * A plain HWP 5 container, or null: not one, or one whose streams are not readable here.
 * A compound file whose sector tables or directory cannot be followed to an end is refused
 * with a CompoundFileError before the container library reads it.
 */
export function openHwp(file: Uint8Array): OpenedHwp | null {
  // an HWPX is a zip, which the container library would inflate whole to find no HWP in it
  if (!hasOle2Signature(file)) return null
  return openHwpFromContainer(readCompoundFile(file))
}

/**
 * The bytes of a stream, inflated when the file deflates its streams; null when the file
 * has no such stream. Throws when the stream is not deflate data, and likewise when it
 * inflates past MAX_STREAM_INFLATE_BYTES: it stops there, without holding the rest.
 */
export function streamOf(opened: OpenedHwp, path: string): Buffer | null {
  const entry = findEntry(opened.cfb, path)
  if (!entry?.content) return null
  const raw = toBuffer(entry.content)
  return opened.compressed
    ? inflateRawSync(raw, { maxOutputLength: MAX_STREAM_INFLATE_BYTES })
    : raw
}

export function sectionCount(opened: OpenedHwp): number {
  let count = 0
  while (count < MAX_SECTIONS && findEntry(opened.cfb, SECTION(count))) count++
  return count
}

const SECTOR = 512
const MINI_SECTOR = 64
const FAT_PER_SECTOR = SECTOR / 4
const END_OF_CHAIN = 0xfffffffe
const FREE = 0xffffffff
/** FAT sectors the header itself lists; more are listed in a chain of sectors of their own */
const HEADER_FAT_SLOTS = 109
/** The library puts a stream of its own, by this name, into every container it writes. */
const LIBRARY_MARKER = 'Sh33tJ5'

/**
 * The container as a file. Two things the library does are undone, because the document
 * is the user's and rhwp must read it back whole:
 * - it adds a marker stream of its own unless it finds one. An unused entry by that name
 *   at the end of the directory is found, and dropped again before anything is written.
 * - it fills the unused entries of the sector tables with "end of chain" rather than
 *   "free". Hangul reads that; rhwp's strict reader does not, and falls back to a reader
 *   that leaves out the preview picture, the summary and the scripts on the next save.
 */
export function writeContainer(cfb: CFB.CFB$Container): Buffer {
  cfb.FileIndex.push({ name: LIBRARY_MARKER, type: 0 } as CFB.CFB$Entry)
  cfb.FullPaths.push(cfb.FullPaths[0] + LIBRARY_MARKER)
  const file = CFB.write(cfb, { type: 'buffer' }) as Buffer
  const sectors = (file.length - SECTOR) / SECTOR
  const sectorAt = (index: number): number => SECTOR + index * SECTOR
  const freeFrom = (tableSectors: number[], used: number): void => {
    tableSectors.forEach((sector, nth) => {
      for (let slot = 0; slot < FAT_PER_SECTOR; slot++) {
        const at = sectorAt(sector) + slot * 4
        if (nth * FAT_PER_SECTOR + slot >= used && file.readUInt32LE(at) === END_OF_CHAIN) {
          file.writeUInt32LE(FREE, at)
        }
      }
    })
  }
  // the sectors of the FAT: the header lists the first ones, a chain of sectors the rest
  const fatSectors: number[] = []
  for (let slot = 0; slot < HEADER_FAT_SLOTS; slot++) {
    const sector = file.readUInt32LE(76 + slot * 4)
    if (sector < sectors) fatSectors.push(sector)
  }
  let more = file.readUInt32LE(68)
  for (let guard = 0; more < sectors && guard < sectors; guard++) {
    for (let slot = 0; slot < FAT_PER_SECTOR - 1; slot++) {
      const sector = file.readUInt32LE(sectorAt(more) + slot * 4)
      if (sector < sectors) fatSectors.push(sector)
    }
    more = file.readUInt32LE(sectorAt(more) + (FAT_PER_SECTOR - 1) * 4)
  }
  const next = (sector: number): number => {
    const table = fatSectors[Math.floor(sector / FAT_PER_SECTOR)]
    return table === undefined
      ? END_OF_CHAIN
      : file.readUInt32LE(sectorAt(table) + (sector % FAT_PER_SECTOR) * 4)
  }
  // the mini FAT is a chain in the FAT; the size of the root entry says how much of it is used
  const miniSectors: number[] = []
  let mini = file.readUInt32LE(60)
  for (let guard = 0; mini < sectors && guard < sectors; guard++) {
    miniSectors.push(mini)
    mini = next(mini)
  }
  const rootSize = file.readUInt32LE(sectorAt(file.readUInt32LE(48)) + 120)
  freeFrom(miniSectors, Math.ceil(rootSize / MINI_SECTOR))
  freeFrom(fatSectors, sectors)
  return file
}

/** The storages and streams of a container; its unused directory entries are not among them. */
export const pathsOf = (opened: OpenedHwp): string[] =>
  opened.cfb.FullPaths.filter((_path, index) => opened.cfb.FileIndex[index]?.type !== 0)

/** The two containers hold the same streams with the same bytes; `changed` ones hold these. */
export function sameStreams(
  before: OpenedHwp,
  after: OpenedHwp,
  changed: Map<string, Buffer>,
): boolean {
  const paths = pathsOf(before)
  const now = pathsOf(after)
  if (paths.length !== now.length) return false
  const nowSet = new Set(now)
  if (!paths.every((path) => nowSet.has(path))) return false
  const root = paths[0] ?? ''
  for (const path of paths) {
    // a storage holds no bytes of its own: that it is still there was checked above
    if (path.endsWith('/')) continue
    const name = `/${path.slice(root.length)}`
    const was = findEntry(before.cfb, name)
    const is = findEntry(after.cfb, name)
    if (!was || !is || was.type !== is.type) return false
    const meant = changed.get(name)
    if (meant) {
      const back = streamOf(after, name)
      if (!back || !back.equals(meant)) return false
    } else if (!toBuffer(was.content).equals(toBuffer(is.content))) {
      return false
    }
  }
  return true
}

/**
 * The file with some streams replaced (`changed`: path → uncompressed bytes), written and
 * read back: null unless every other stream came back as it was and the changed ones as
 * meant.
 */
export function rewriteStreams(opened: OpenedHwp, changed: Map<string, Buffer>): Buffer | null {
  for (const [path, data] of changed) {
    const entry = findEntry(opened.cfb, path)
    if (!entry) return null
    const content = opened.compressed ? deflateRawSync(data) : data
    entry.content = content
    entry.size = content.length
  }
  const written = writeContainer(opened.cfb)
  const check = openHwp(written)
  return check && sameStreams(opened, check, changed) ? written : null
}
