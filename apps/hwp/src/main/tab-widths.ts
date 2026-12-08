import { crc32, deflateRawSync, inflateRawSync } from 'node:zlib'
import {
  CTRL_HEADER,
  LIST_HEADER,
  MAX_STREAM_INFLATE_BYTES,
  PARA_HEADER,
  PARA_TEXT,
  SECTION,
  openHwp,
  recordsOf,
  rewriteStreams,
  sectionCount,
  streamOf,
} from './hwp5-file'
import type { HwpRecord } from './hwp5-file'
import type { HwpFormat, MeasuredTab, TabMeasure, TabSpot } from '../shared/ipc'

export type { MeasuredTab, TabMeasure, TabSpot }

/**
 * Hangul keeps, inside every tab character, how far that tab reaches and how it is drawn
 * (its kind and its leader), and draws the tab with those values when it opens the file.
 * rhwp 0.8.7 lays a tab out from the paragraph's tab stops, and a tab typed in the editor
 * is written with none of those values: Hangul then draws it with no width at all. So on
 * save the tabs the engine wrote without values are found, the editor measures them as it
 * lays them out, and the values are written into those tabs (decision 0026). Nothing else
 * of the file changes.
 *
 * Tabs are looked for in body paragraphs and in the cells of tables in them, at any depth.
 * Tabs in headers, footers, notes and text boxes keep what the engine wrote.
 */

/** A save measures at most this many tabs; a document typed in the editor has far fewer. */
export const MAX_NEW_TABS = 5000
/** No tab reaches further than a page is wide; this bounds what is written. */
const MAX_TAB_WIDTH = 0x7fffffff
const MAX_TAB_KIND = 3
const MAX_TAB_FILL = 0xff

const keyOf = (spot: TabSpot): string =>
  [spot.sec, spot.para, ...spot.cells.map((s) => `${s.table}.${s.cell}.${s.para}`), spot.tab].join(
    '/',
  )

const validMeasure = (tab: TabMeasure): boolean =>
  Number.isInteger(tab.width) &&
  tab.width > 0 &&
  tab.width <= MAX_TAB_WIDTH &&
  Number.isInteger(tab.type) &&
  tab.type >= 0 &&
  tab.type <= MAX_TAB_KIND &&
  Number.isInteger(tab.fill) &&
  tab.fill >= 0 &&
  tab.fill <= MAX_TAB_FILL

// ---- HWP 5 ----

/** A table's control: its id, four characters, read as a little-endian number. */
const TABLE_CONTROL = 0x74626c20 // 'tbl '
const TAB = 9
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

/**
 * Where the code units after a tab character start in a paragraph text, for each tab, and
 * whether the engine wrote it without values: width zero, and no kind or the left kind.
 */
function tabsInText(data: Buffer, text: HwpRecord): { at: number; empty: boolean }[] {
  const tabs: { at: number; empty: boolean }[] = []
  let at = text.body
  while (at + 1 < text.end) {
    const unit = data.readUInt16LE(at)
    if (unit < 32 && (LONG_CHAR_MASK & (1 << unit)) !== 0) {
      if (at + 16 > text.end) break
      if (unit === TAB) {
        const ext = at + 2
        const kind = data.readUInt16LE(ext + 4)
        const empty =
          data.readUInt32LE(ext) === 0 &&
          (kind === 0 || kind === 0x0100) &&
          data.readUInt16LE(ext + 6) === 0 &&
          data.readUInt16LE(ext + 8) === 0 &&
          data.readUInt16LE(ext + 10) === 0
        tabs.push({ at: ext, empty })
      }
      at += 16
    } else {
      at += 2
    }
  }
  return tabs
}

interface FoundTab {
  spot: TabSpot
  /** where its values go in the section stream */
  at: number
}

/** The tabs without values in the paragraphs of one list (a section body or a cell). */
function walkHwpList(
  data: Buffer,
  records: HwpRecord[],
  from: number,
  to: number,
  level: number,
  spotOf: (k: number) => Omit<TabSpot, 'tab' | 'tabs'>,
  out: FoundTab[],
): void {
  let k = -1
  let i = from
  while (i < to) {
    const record = records[i]!
    if (record.tag !== PARA_HEADER || record.level !== level) {
      i++
      continue
    }
    k++
    let end = i + 1
    while (end < to && records[end]!.level > level) end++
    const place = spotOf(k)
    let tables = 0
    for (let j = i + 1; j < end; j++) {
      const child = records[j]!
      if (child.level !== level + 1) continue
      if (child.tag === PARA_TEXT) {
        const tabs = tabsInText(data, child)
        tabs.forEach((tab, nth) => {
          if (tab.empty) out.push({ spot: { ...place, tab: nth, tabs: tabs.length }, at: tab.at })
        })
      } else if (
        child.tag === CTRL_HEADER &&
        child.end - child.body >= 4 &&
        data.readUInt32LE(child.body) === TABLE_CONTROL
      ) {
        const table = tables++
        let tableEnd = j + 1
        while (tableEnd < end && records[tableEnd]!.level > level + 1) tableEnd++
        // each cell: a list header, then its paragraphs, all one level below the control
        let cell = -1
        let m = j + 1
        while (m < tableEnd) {
          const head = records[m]!
          if (head.level !== level + 2 || head.tag !== LIST_HEADER) {
            m++
            continue
          }
          cell++
          let cellEnd = m + 1
          while (
            cellEnd < tableEnd &&
            !(records[cellEnd]!.level === level + 2 && records[cellEnd]!.tag === LIST_HEADER)
          ) {
            cellEnd++
          }
          const thisCell = cell
          walkHwpList(
            data,
            records,
            m + 1,
            cellEnd,
            level + 2,
            (p) => ({
              sec: place.sec,
              para: place.para,
              cells: [...place.cells, { table, cell: thisCell, para: p }],
            }),
            out,
          )
          m = cellEnd
        }
      }
    }
    i = end
  }
}

function selectWantedTabs(
  spots: readonly TabSpot[],
  measured: readonly MeasuredTab[],
): Map<string, TabMeasure> {
  const byKey = new Map<string, TabSpot>()
  const limit = Math.min(spots.length, MAX_NEW_TABS)
  for (let i = 0; i < limit; i++) {
    const spot = spots[i]!
    byKey.set(keyOf(spot), spot)
  }
  const wanted = new Map<string, TabMeasure>()
  const measureLimit = Math.min(measured.length, MAX_NEW_TABS)
  for (let i = 0; i < measureLimit; i++) {
    const tab = measured[i]!
    const key = keyOf(tab)
    const spot = byKey.get(key)
    // the paragraph's tab count is part of the place: one that does not match is not written
    if (spot && spot.tabs === tab.tabs && validMeasure(tab)) {
      wanted.set(key, { width: tab.width, type: tab.type, fill: tab.fill })
    }
  }
  return wanted
}

/**
 * Find empty-width tabs across already-inflated HWP5 sections and patch the ones with
 * valid measures, returning only the mutated section buffers (never re-parsing CFB).
 */
export function patchHwpTabsInSections(
  count: number,
  readSection: (sec: number) => { data: Buffer; records: HwpRecord[] } | null,
  measured: readonly MeasuredTab[],
): { changed: Map<number, Buffer>; written: number } | null {
  const sections: { section: number; data: Buffer; found: FoundTab[] }[] = []
  const allSpots: TabSpot[] = []
  for (let sec = 0; sec < count; sec++) {
    const parsed = readSection(sec)
    if (!parsed) return null
    const found: FoundTab[] = []
    walkHwpList(
      parsed.data,
      parsed.records,
      0,
      parsed.records.length,
      0,
      (k) => ({ sec, para: k, cells: [] }),
      found,
    )
    for (const tab of found) allSpots.push(tab.spot)
    sections.push({ section: sec, data: parsed.data, found })
  }
  const wanted = selectWantedTabs(allSpots, measured)
  if (wanted.size === 0) return { changed: new Map(), written: 0 }
  const changed = new Map<number, Buffer>()
  for (const { section, data: source, found } of sections) {
    let data: Buffer | null = null
    for (const tab of found) {
      const value = wanted.get(keyOf(tab.spot))
      if (!value) continue
      data ??= Buffer.from(source)
      data.writeUInt32LE(value.width, tab.at)
      // the kind one above how tab stops number it, in the high byte; the leader in the low one
      data.writeUInt16LE(((value.type + 1) << 8) | value.fill, tab.at + 4)
    }
    if (data) changed.set(section, data)
  }
  return { changed, written: changed.size > 0 ? wanted.size : 0 }
}

function hwpTabs(file: Uint8Array): { section: number; found: FoundTab[] }[] | null {
  const opened = openHwp(file)
  if (!opened) return null
  const sections: { section: number; found: FoundTab[] }[] = []
  const count = sectionCount(opened)
  for (let sec = 0; sec < count; sec++) {
    const data = streamOf(opened, SECTION(sec))
    const records = data ? recordsOf(data) : null
    if (!data || !records) return null
    const found: FoundTab[] = []
    walkHwpList(data, records, 0, records.length, 0, (k) => ({ sec, para: k, cells: [] }), found)
    sections.push({ section: sec, found })
  }
  return sections
}

function writeHwpTabs(
  file: Uint8Array,
  measured: readonly MeasuredTab[],
): { bytes: Uint8Array; written: number } {
  const opened = openHwp(file)
  if (!opened) return { bytes: file, written: 0 }
  const count = sectionCount(opened)
  const patched = patchHwpTabsInSections(
    count,
    (sec) => {
      const data = streamOf(opened, SECTION(sec))
      const records = data ? recordsOf(data) : null
      return data && records ? { data, records } : null
    },
    measured,
  )
  if (!patched || patched.changed.size === 0) return { bytes: file, written: 0 }
  const streamUpdates = new Map<string, Buffer>()
  for (const [sec, data] of patched.changed) streamUpdates.set(SECTION(sec), data)
  const written = rewriteStreams(opened, streamUpdates)
  return written
    ? {
        bytes: new Uint8Array(written.buffer, written.byteOffset, written.byteLength),
        written: patched.written,
      }
    : { bytes: file, written: 0 }
}

// ---- HWPX ----

interface ZipEntry {
  name: string
  /** the central directory record */
  central: Buffer
  /** where its local header starts, and where the next entry's does */
  start: number
  end: number
  method: number
  compressedSize: number
  dataStart: number
  /** its place in the central directory */
  order: number
}

const LOCAL_SIGNATURE = 0x04034b50
const CENTRAL_SIGNATURE = 0x02014b50
const END_SIGNATURE = 0x06054b50
const END_SIZE = 22
const MAX_COMMENT = 0xffff
const STORED = 0
const DEFLATED = 8
/** general purpose flags: sizes follow the data; encrypted */
const DATA_DESCRIPTOR = 0x8
const ENCRYPTED_ENTRY = 0x1
const SECTION_PART = /^Contents\/section(\d+)\.xml$/

/** The entries of a zip in the order of the file, or null for one this does not handle. */
function zipEntries(zip: Buffer): { entries: ZipEntry[]; centralStart: number } | null {
  let endAt = -1
  for (
    let at = zip.length - END_SIZE;
    at >= Math.max(0, zip.length - END_SIZE - MAX_COMMENT);
    at--
  ) {
    if (zip.readUInt32LE(at) === END_SIGNATURE) {
      endAt = at
      break
    }
  }
  if (endAt < 0) return null
  const count = zip.readUInt16LE(endAt + 10)
  const centralSize = zip.readUInt32LE(endAt + 12)
  const centralStart = zip.readUInt32LE(endAt + 16)
  // zip64 and archives split over disks are not written by the engine
  if (count === 0xffff || centralStart === 0xffffffff || zip.readUInt16LE(endAt + 4) !== 0) {
    return null
  }
  if (centralStart + centralSize > endAt) return null
  const entries: ZipEntry[] = []
  let at = centralStart
  for (let n = 0; n < count; n++) {
    if (at + 46 > endAt || zip.readUInt32LE(at) !== CENTRAL_SIGNATURE) return null
    const flags = zip.readUInt16LE(at + 8)
    const method = zip.readUInt16LE(at + 10)
    const compressedSize = zip.readUInt32LE(at + 20)
    const nameLength = zip.readUInt16LE(at + 28)
    const length = 46 + nameLength + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32)
    const start = zip.readUInt32LE(at + 42)
    if (flags & ENCRYPTED_ENTRY) return null
    if (start + 30 > centralStart || zip.readUInt32LE(start) !== LOCAL_SIGNATURE) return null
    const dataStart = start + 30 + zip.readUInt16LE(start + 26) + zip.readUInt16LE(start + 28)
    entries.push({
      name: zip.toString('utf8', at + 46, at + 46 + nameLength),
      central: Buffer.from(zip.subarray(at, at + length)),
      start,
      end: 0,
      method,
      compressedSize,
      dataStart,
      order: n,
    })
    at += length
  }
  const ordered = [...entries].sort((a, b) => a.start - b.start)
  ordered.forEach((entry, index) => {
    entry.end = ordered[index + 1]?.start ?? centralStart
  })
  if (ordered.some((entry) => entry.dataStart + entry.compressedSize > entry.end)) return null
  return { entries: ordered, centralStart }
}

/**
 * The bytes of an entry, or null for a compression this does not handle. Throws when the
 * entry is not deflate data, and likewise when it inflates past the ceiling an HWP 5 stream
 * has: a section as XML is the same section, in the longer form.
 */
function entryData(zip: Buffer, entry: ZipEntry): Buffer | null {
  const raw = zip.subarray(entry.dataStart, entry.dataStart + entry.compressedSize)
  if (entry.method === STORED) return Buffer.from(raw)
  if (entry.method === DEFLATED) {
    return inflateRawSync(raw, { maxOutputLength: MAX_STREAM_INFLATE_BYTES })
  }
  return null
}

/** The zip with some entries' content replaced; every other entry's bytes are copied as they were. */
function rewriteZip(
  zip: Buffer,
  parts: { entries: ZipEntry[] },
  changed: Map<string, Buffer>,
): Buffer {
  const pieces: Buffer[] = []
  const central: Buffer[] = []
  let offset = 0
  for (const entry of parts.entries) {
    const content = changed.get(entry.name)
    const record = Buffer.from(entry.central)
    record.writeUInt32LE(offset, 42)
    if (!content) {
      const piece = zip.subarray(entry.start, entry.end)
      pieces.push(piece)
      offset += piece.length
    } else {
      const data = entry.method === STORED ? content : deflateRawSync(content)
      const crc = crc32(content)
      const nameAndExtra = zip.subarray(entry.start + 30, entry.dataStart)
      const local = Buffer.from(zip.subarray(entry.start, entry.start + 30))
      // the sizes go in the header now, so no descriptor follows the data
      local.writeUInt16LE(local.readUInt16LE(6) & ~DATA_DESCRIPTOR, 6)
      local.writeUInt32LE(crc, 14)
      local.writeUInt32LE(data.length, 18)
      local.writeUInt32LE(content.length, 22)
      record.writeUInt16LE(record.readUInt16LE(8) & ~DATA_DESCRIPTOR, 8)
      record.writeUInt32LE(crc, 16)
      record.writeUInt32LE(data.length, 20)
      record.writeUInt32LE(content.length, 24)
      pieces.push(local, nameAndExtra, data)
      offset += local.length + nameAndExtra.length + data.length
    }
    central.push(record)
  }
  // the central directory in its own order, as it was
  const directory = Buffer.concat(
    parts.entries
      .map((entry, index) => ({ order: entry.order, record: central[index]! }))
      .sort((a, b) => a.order - b.order)
      .map((entry) => entry.record),
  )
  const end = Buffer.alloc(END_SIZE)
  end.writeUInt32LE(END_SIGNATURE, 0)
  end.writeUInt16LE(parts.entries.length, 8)
  end.writeUInt16LE(parts.entries.length, 10)
  end.writeUInt32LE(directory.length, 12)
  end.writeUInt32LE(offset, 16)
  return Buffer.concat([...pieces, directory, end])
}

interface XmlTab {
  spot: Omit<TabSpot, 'tab' | 'tabs'> & { tab: number }
  /** the tab element in the section text */
  start: number
  end: number
  /** where its paragraph's tab count is kept until the paragraph closes */
  counter: { tabs: number }
}

const TAG = /<(\/?)([A-Za-z_][\w.-]*:)?([A-Za-z_][\w.-]*)((?:[^>"']|"[^"]*"|'[^']*')*?)(\/?)>/g
const WIDTH_ATTR = /\swidth="([^"]*)"/

/**
 * The tabs without values of one section part: `width="0"` (the engine's way of writing a
 * tab with none) in body paragraphs and the cells of tables in them.
 */
function xmlTabs(xml: string, sec: number): XmlTab[] {
  // Fast path: sections without any empty-width tab cannot produce a tab spot.
  if (!xml.includes('width="0"')) return []
  interface Frame {
    name: string
    /** for a paragraph: where it is, or null when it is not one looked at */
    place?: Omit<TabSpot, 'tab' | 'tabs'> | null
    counter?: { tabs: number }
    tables?: number
    /** for a table: its place among its paragraph's tables, and its cells so far */
    table?: number
    cells?: number
    /** for a cell: which one, and its paragraphs so far */
    cell?: number
    paras?: number
  }
  const stack: Frame[] = []
  const out: XmlTab[] = []
  let bodyParas = 0
  const nearest = (name: string): Frame | undefined => {
    for (let i = stack.length - 1; i >= 0; i--) if (stack[i]!.name === name) return stack[i]
    return undefined
  }
  for (const match of xml.matchAll(TAG)) {
    const [whole, closing, , name, attrs, selfClosing] = match
    if (whole.startsWith('<?') || whole.startsWith('<!')) continue
    if (closing) {
      // close up to the matching element
      for (let i = stack.length - 1; i >= 0; i--) {
        if (stack[i]!.name === name) {
          stack.length = i
          break
        }
      }
      continue
    }
    const frame: Frame = { name: name! }
    if (name === 'p') {
      const parent = stack[stack.length - 1]
      if (parent?.name === 'sec') {
        frame.place = { sec, para: bodyParas++, cells: [] }
      } else if (parent?.name === 'subList' && stack[stack.length - 2]?.name === 'tc') {
        const cell = stack[stack.length - 2]!
        const table = nearest('tbl')
        // the paragraph the table sits in: the nearest one below the table
        let outer: Frame | undefined
        for (let i = table ? stack.lastIndexOf(table) - 1 : -1; i >= 0; i--) {
          if (stack[i]!.name === 'p') {
            outer = stack[i]
            break
          }
        }
        const k = cell.paras ?? 0
        cell.paras = k + 1
        frame.place =
          outer?.place && table?.table !== undefined && cell.cell !== undefined
            ? {
                sec,
                para: outer.place.para,
                cells: [...outer.place.cells, { table: table.table, cell: cell.cell, para: k }],
              }
            : null
      } else {
        frame.place = null
      }
      frame.counter = { tabs: 0 }
      frame.tables = 0
    } else if (name === 'tbl') {
      const para = nearest('p')
      if (para) {
        frame.table = para.tables ?? 0
        para.tables = frame.table + 1
      }
      frame.cells = 0
    } else if (name === 'tc') {
      const table = nearest('tbl')
      if (table) {
        frame.cell = table.cells ?? 0
        table.cells = frame.cell + 1
      }
    } else if (name === 'tab') {
      const para = nearest('p')
      if (para?.counter) {
        const nth = para.counter.tabs++
        if (para.place && WIDTH_ATTR.exec(attrs!)?.[1] === '0') {
          out.push({
            spot: { ...para.place, tab: nth },
            start: match.index,
            end: match.index + whole.length,
            counter: para.counter,
          })
        }
      }
    }
    if (!selfClosing) stack.push(frame)
  }
  return out
}

function hwpxSections(zip: Buffer): {
  parts: { entries: ZipEntry[] }
  sections: { name: string; sec: number; xml: string; tabs: XmlTab[] }[]
} | null {
  const parts = zipEntries(zip)
  if (!parts) return null
  const sections: { name: string; sec: number; xml: string; tabs: XmlTab[] }[] = []
  for (const entry of parts.entries) {
    const match = SECTION_PART.exec(entry.name)
    if (!match) continue
    const data = entryData(zip, entry)
    if (!data) return null
    const xml = data.toString('utf8')
    const sec = Number(match[1])
    sections.push({ name: entry.name, sec, xml, tabs: xmlTabs(xml, sec) })
  }
  return { parts, sections }
}

const xmlSpot = (tab: XmlTab): TabSpot => ({ ...tab.spot, tabs: tab.counter.tabs })

function writeHwpxTabs(
  file: Uint8Array,
  measured: readonly MeasuredTab[],
): { bytes: Uint8Array; written: number } {
  const zip = Buffer.from(file.buffer, file.byteOffset, file.byteLength)
  const read = hwpxSections(zip)
  if (!read) return { bytes: file, written: 0 }
  const sorted = [...read.sections].sort((a, b) => a.sec - b.sec)
  const allSpots = sorted.flatMap((section) => section.tabs.map(xmlSpot))
  const wanted = selectWantedTabs(allSpots, measured)
  if (wanted.size === 0) return { bytes: file, written: 0 }
  const changed = new Map<string, Buffer>()
  for (const section of read.sections) {
    if (section.tabs.length === 0) continue
    const chunks: string[] = []
    let at = 0
    let any = false
    for (const tab of section.tabs) {
      const value = wanted.get(keyOf(xmlSpot(tab)))
      if (!value) continue
      const element = section.xml
        .slice(tab.start, tab.end)
        .replace(/\swidth="[^"]*"/, ` width="${value.width}"`)
        .replace(/\sleader="[^"]*"/, ` leader="${value.fill}"`)
        .replace(/\stype="[^"]*"/, ` type="${value.type + 1}"`)
      chunks.push(section.xml.slice(at, tab.start), element)
      at = tab.end
      any = true
    }
    if (any) {
      chunks.push(section.xml.slice(at))
      changed.set(section.name, Buffer.from(chunks.join(''), 'utf8'))
    }
  }
  if (changed.size === 0) return { bytes: file, written: 0 }
  const written = rewriteZip(zip, read.parts, changed)
  // read back: every changed entry inflates to what was meant, and every unchanged entry's
  // compressed bytes and central metadata came back identical without re-inflating binary assets
  const check = zipEntries(written)
  if (!check || check.entries.length !== read.parts.entries.length) {
    return { bytes: file, written: 0 }
  }
  for (const [index, entry] of check.entries.entries()) {
    const was = read.parts.entries[index]!
    if (entry.name !== was.name) return { bytes: file, written: 0 }
    const meant = changed.get(entry.name)
    if (meant) {
      const now = entryData(written, entry)
      if (!now || !now.equals(meant)) return { bytes: file, written: 0 }
    } else if (
      entry.method !== was.method ||
      entry.compressedSize !== was.compressedSize ||
      !entry.central.subarray(8, 28).equals(was.central.subarray(8, 28)) ||
      !written
        .subarray(entry.dataStart, entry.dataStart + entry.compressedSize)
        .equals(zip.subarray(was.dataStart, was.dataStart + was.compressedSize))
    ) {
      return { bytes: file, written: 0 }
    }
  }
  return {
    bytes: new Uint8Array(written.buffer, written.byteOffset, written.byteLength),
    written: wanted.size,
  }
}

// ---- both ----

/** A memo field's opening anchor in HWPX section XML. */
const HWPX_MEMO_FIELD = /<[^>]*\btype\s*=\s*["']MEMO["'][^>]*>/g

/**
 * How many memo anchors a HWPX file's section XML holds, or null when the zip or a
 * section cannot be read. This is the raw count: the engine may not model every one.
 */
export function hwpxMemoCountOf(file: Uint8Array): number | null {
  try {
    const zip = Buffer.from(file.buffer, file.byteOffset, file.byteLength)
    const parts = zipEntries(zip)
    if (!parts) return null
    let count = 0
    for (const entry of parts.entries) {
      if (!SECTION_PART.test(entry.name)) continue
      const data = entryData(zip, entry)
      if (!data) return null
      const xml = data.toString('utf8')
      if (!xml.includes('MEMO')) continue
      count += xml.match(HWPX_MEMO_FIELD)?.length ?? 0
    }
    return count
  } catch {
    return null
  }
}

/**
 * The tabs the engine wrote without values, in the order of the file; at most
 * MAX_NEW_TABS. Empty for a file without any, or one that cannot be read here. Never throws.
 */
export function newTabsOf(file: Uint8Array, format: HwpFormat): TabSpot[] {
  try {
    if (format === 'hwp') {
      return (hwpTabs(file) ?? [])
        .flatMap((section) => section.found.map((tab) => tab.spot))
        .slice(0, MAX_NEW_TABS)
    }
    const read = hwpxSections(Buffer.from(file.buffer, file.byteOffset, file.byteLength))
    return (read?.sections ?? [])
      .sort((a, b) => a.sec - b.sec)
      .flatMap((section) => section.tabs.map(xmlSpot))
      .slice(0, MAX_NEW_TABS)
  } catch {
    return []
  }
}

/**
 * The file with the measured values written into the tabs that have none. Only such tabs
 * are written, each one found again by its place in the file; a measure for a place that
 * holds no such tab is dropped. The file comes back as it was when nothing can be written,
 * and when the result cannot be read back as meant. Never throws: a save does not fail on
 * this.
 */
export function writeTabWidths(
  file: Uint8Array,
  format: HwpFormat,
  measured: readonly MeasuredTab[],
): { bytes: Uint8Array; written: number } {
  try {
    if (measured.length === 0) return { bytes: file, written: 0 }
    return format === 'hwp' ? writeHwpTabs(file, measured) : writeHwpxTabs(file, measured)
  } catch {
    return { bytes: file, written: 0 }
  }
}
