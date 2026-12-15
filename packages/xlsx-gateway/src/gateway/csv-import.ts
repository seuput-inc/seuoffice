/// CSV parsing for the import path. Values only: cells that look like plain
/// numbers become numeric, everything else stays text (leading zeros survive).
///
/// The sheets renderer imports this module (Data › From Text/CSV), so it stays
/// free of node APIs: the half that writes the xlsx archive lives in
/// csv-import-xlsx, which only the desktop path loads.

import { normalizeEncoding, TextDecoder as StandardDecoder } from '@exodus/bytes/encoding-lite.js'

import { callGateway } from './gateway-wasm'

/** Excel's sheet bounds; anything past them cannot land in a workbook anyway. */
export const MAX_CSV_ROWS = 1_048_576
export const MAX_CSV_COLS = 16_384

// Excel writes CSV in the system's legacy charset, not UTF-8 (GBK on Chinese
// Windows, Shift_JIS on Japanese), so decoding everything as UTF-8 turns every
// non-ASCII cell into replacement characters.
const LEGACY_CHARSETS = ['gb18030', 'shift_jis', 'big5', 'euc-kr', 'windows-1252'] as const

function decode(
  bytes: Uint8Array,
  charset: string,
  fatal = false,
  Decoder: typeof TextDecoder = TextDecoder,
): string | null {
  try {
    return new Decoder(charset, { fatal }).decode(bytes)
  } catch {
    return null
  }
}

/** the charsets whose index tables (about 150 KB) live in @exodus/bytes/encoding.js */
const MULTI_BYTE: Record<string, true> = {
  big5: true,
  'euc-kr': true,
  'euc-jp': true,
  'iso-2022-jp': true,
  shift_jis: true,
  gbk: true,
  gb18030: true,
}

let multiByteDecoder: Promise<typeof TextDecoder> | undefined

/**
 * Legacy charsets decode by the Encoding Standard, in JavaScript, the way a
 * browser and the programs that wrote the files read them. Node's own decoder
 * (the main process, the CLI) reads euc-kr without the 8,822 Unified Hangul
 * Code syllables, big5 without HKSCS, shift_jis 0x80 as an error, and lacks
 * x-user-defined. The multi-byte tables load the first time a file needs one;
 * if they cannot load, the host's decoder still reads what it can.
 */
function loadMultiByteDecoder(): Promise<typeof TextDecoder> {
  // dynamic on purpose: the bundler splits the tables off the renderer's main chunk
  multiByteDecoder ??= import('@exodus/bytes/encoding.js').then(
    () => StandardDecoder as typeof TextDecoder,
    () => TextDecoder,
  )
  return multiByteDecoder
}

/** The decoder for a charset label; only a multi-byte charset loads the tables. */
export async function decoderFor(label: string): Promise<typeof TextDecoder> {
  const encoding = normalizeEncoding(label)
  if (encoding !== null && Object.hasOwn(MULTI_BYTE, encoding)) return loadMultiByteDecoder()
  return StandardDecoder as typeof TextDecoder
}

const WINDOW = 256 * 1024
const MAX_WINDOW = 8 * 1024 * 1024

/// Keep each WASM message bounded and valid UTF-16, even at an emoji.
function windowAt(text: string, start: number, size: number): string {
  let end = Math.min(text.length, start + size)
  const unit = text.charCodeAt(end - 1)
  if (end < text.length && unit >= 0xd800 && unit <= 0xdbff) end += 1
  return text.slice(start, end)
}

interface Score {
  readonly points: number
  readonly hangul: number
  readonly common: number
  readonly nonAscii: number
}

function profile(text: string): Score {
  const total = { points: 0, hangul: 0, common: 0, nonAscii: 0 }
  for (let start = 0; start < text.length;) {
    const chunk = windowAt(text, start, WINDOW)
    const part = callGateway<Score>('imports.score', [chunk])
    total.points += part.points
    total.hangul += part.hangul
    total.common += part.common
    total.nonAscii += part.nonAscii
    start += chunk.length
  }
  return total
}

export function looksKorean(text: string): boolean {
  const { hangul, common, nonAscii } = profile(text)
  return hangul >= 6 && hangul / nonAscii >= 0.8 && common / hangul >= 0.75
}

function sniffUtf16WithoutBom(bytes: Uint8Array): string | null {
  return callGateway('imports.utf16', [Array.from(bytes.subarray(0, 1024))])
}

/**
 * Decodes CSV bytes: BOM, then strict UTF-8, then the legacy charsets Excel
 * writes, read by the Encoding Standard. `preferred` (from the language the
 * install asks for) breaks the ties those charsets produce — GBK and
 * Shift_JIS both decode the same bytes to plausible-looking but different CJK.
 */
export async function decodeCsvBuffer(bytes: Uint8Array, preferred?: string): Promise<string> {
  if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) {
    return decode(bytes.subarray(3), 'utf-8') ?? ''
  }
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return decode(bytes.subarray(2), 'utf-16le') ?? ''
  if (bytes[0] === 0xfe && bytes[1] === 0xff) return decode(bytes.subarray(2), 'utf-16be') ?? ''
  const bomless = sniffUtf16WithoutBom(bytes)
  if (bomless) return decode(bytes, bomless) ?? ''

  const utf8 = decode(bytes, 'utf-8', true)
  if (utf8 !== null) return utf8

  // the candidates below include multi-byte charsets
  const Decoder = await loadMultiByteDecoder()
  // Korean Excel CSVs (code page 949) decode as plausible GBK too, so without a
  // Korean locale they came out as Chinese. Pick Korean from the bytes alone, but
  // only when the machine's language does not already claim another charset that
  // reads the bytes cleanly, and the text is overwhelmingly Hangul.
  if (!preferred || preferred === 'euc-kr' || decode(bytes, preferred, true, Decoder) === null) {
    const korean = decode(bytes, 'euc-kr', true, Decoder)
    if (korean !== null && looksKorean(korean)) return korean
  }

  let best = decode(bytes, 'utf-8') ?? ''
  let bestScore = profile(best).points
  const utf16 = ['utf-16le', 'utf-16be'] as const
  const candidates = preferred ? [preferred, ...LEGACY_CHARSETS] : LEGACY_CHARSETS
  // CJK-only UTF-16 carries too few NUL bytes for the sniffer above; let the scorer pick.
  for (const charset of [...utf16, ...candidates]) {
    const candidate = decode(bytes, charset, false, Decoder)
    if (candidate === null) continue
    const candidateScore = profile(candidate).points
    if (candidateScore > bestScore) {
      best = candidate
      bestScore = candidateScore
    }
  }
  return best
}

/**
 * Where an import is: 'read' is the text being parsed, 'write' is the
 * workbook being written. The two are separate because the write is where
 * the time goes.
 */
export type CsvImportPhase = 'read' | 'write'

export interface CsvImportProgress {
  readonly phase: CsvImportPhase
  /** 0..1 within the phase */
  readonly fraction: number
}

export interface CsvImportOptions {
  /** called as the import advances */
  readonly onProgress?: (progress: CsvImportProgress) => void
  /** aborts the import; the conversion throws */
  readonly signal?: AbortSignal
}

export interface CsvGridShape {
  readonly rows: number
  readonly columns: number
}

interface Header {
  readonly declared?: string
  readonly delimiter: string
  readonly skip: number
}

function header(input: string): Header {
  return callGateway('imports.sniff', [windowAt(input, 0, 65536)])
}

export function splitSepDeclaration(text: string): { text: string; delimiter?: string } {
  const { declared, skip } = header(text)
  return declared === undefined ? { text } : { text: text.slice(skip), delimiter: declared }
}

export function sniffDelimiter(input: string): string {
  return header(input).delimiter
}

interface Summary extends CsvGridShape {
  readonly header: number
  readonly agree: boolean
  readonly last_width: number
}

interface Page {
  readonly batch: readonly (number | string[])[]
  readonly consumed: number
  readonly state: Summary
}

interface ScanOptions {
  readonly onOffset?: (chars: number) => void
  readonly signal?: AbortSignal
}

/// A page ends on a complete record. Resubmit an incomplete suffix with
/// more input, doubling the window only for a record larger than a page.
function* scan(
  input: string,
  delimiter: string,
  mode: 'read' | 'shape' | 'guard',
  options?: ScanOptions,
): Generator<Page> {
  options?.signal?.throwIfAborted()
  const { skip } = header(input)
  let start = input.charCodeAt(skip) === 0xfeff ? skip + 1 : skip
  let state: Summary | null = null
  let size = WINDOW
  let report = start + WINDOW
  while (start < input.length) {
    const chunk = windowAt(input, start, size)
    const page: Page = callGateway('imports.scan', [
      chunk,
      delimiter,
      start + chunk.length === input.length,
      mode,
      state,
    ])
    if (page.consumed === 0) {
      if (size >= MAX_WINDOW) throw new Error('CSV import rejected: record too large')
      size *= 2
      continue
    }
    size = WINDOW
    start += page.consumed
    state = page.state
    if (start >= report) {
      options?.signal?.throwIfAborted()
      options?.onOffset?.(start)
      report = start + WINDOW
    }
    yield page
  }
}

export function* csvRows(
  input: string,
  delimiter: string,
  options?: ScanOptions,
): Generator<string[]> {
  let held: number[] = []
  for (const { batch } of scan(input, delimiter, 'read', options)) {
    for (const row of batch) {
      if (typeof row === 'number') {
        held.push(row)
        continue
      }
      if (held.length) {
        for (const width of held) yield Array<string>(width).fill('')
        held = []
      }
      yield row
    }
  }
}

export function parseCsv(input: string, delimiter = sniffDelimiter(input)): string[][] {
  return [...csvRows(input, delimiter)]
}

export function isNumericCell(value: string): boolean {
  return callGateway('imports.numeric', [value])
}

export function quotedTextFormula(value: string): string | null {
  return callGateway('imports.quoted', [value])
}

export function escapeXml(value: string): string {
  return callGateway('imports.escape', [value])
}

export function csvGridShape(
  input: string,
  delimiter: string,
  options?: CsvImportOptions,
): CsvGridShape {
  let rows = 0,
    columns = 1
  for (const { state } of scan(input, delimiter, 'shape', {
    onOffset: (chars) => options?.onProgress?.({ phase: 'read', fraction: chars / input.length }),
    ...(options?.signal ? { signal: options.signal } : {}),
  })) {
    rows = state.rows
    columns = state.columns
  }
  options?.onProgress?.({ phase: 'read', fraction: 1 })
  return { rows, columns }
}

function widths(text: string, delimiter: string): Summary | undefined {
  let result: Summary | undefined
  for (const { state } of scan(text, delimiter, 'guard')) result = state
  return result
}

export function resolveImportDelimiter(csvText: string): string {
  const { declared, delimiter } = header(csvText)
  if (declared !== undefined || delimiter === ',') return delimiter
  const summary = widths(csvText, delimiter)
  if (!summary?.rows || summary.header !== 1 || summary.agree) return delimiter
  return (widths(csvText, ',')?.last_width ?? 0) <= 1 ? ',' : delimiter
}

interface XmlBatch {
  readonly xml: readonly string[]
  readonly columns: number
}

/// The stream and the in-memory path use the same worksheet writer.
function* xmlBatches(rows: Iterable<readonly string[]>): Generator<XmlBatch> {
  let offset = 0
  let batch: (readonly string[])[] = []
  let size = 0
  for (const row of rows) {
    for (const cell of row) size += cell.length + 3
    batch.push(row)
    if (batch.length >= 512 || size >= 65536) {
      yield callGateway<XmlBatch>('imports.rows', [batch, offset])
      offset += batch.length
      batch = []
      size = 0
    }
  }
  if (batch.length > 0) yield callGateway<XmlBatch>('imports.rows', [batch, offset])
}

function frame(shape: CsvGridShape, merges: readonly string[]): [string, string] {
  return callGateway('imports.frame', [shape, merges])
}

export function* worksheetXmlChunks(
  rows: Iterable<readonly string[]>,
  shape: CsvGridShape,
  merges: readonly string[] = [],
  options?: { readonly onRow?: (rowsWritten: number) => void },
): Generator<string> {
  const [start, end] = frame(shape, merges)
  yield start
  let count = 0
  for (const { xml } of xmlBatches(rows)) {
    for (const row of xml) {
      if (row) yield row
      options?.onRow?.(++count)
    }
  }
  yield end
}

export function buildWorksheetXml(
  rows: readonly (readonly string[])[],
  merges: readonly string[] = [],
): string {
  const parts: string[] = []
  let columns = 1
  for (const batch of xmlBatches(rows)) {
    columns = Math.max(columns, batch.columns)
    parts.push(batch.xml.join(''))
  }
  const [start, end] = frame({ rows: rows.length, columns }, merges)
  return start + parts.join('') + end
}
