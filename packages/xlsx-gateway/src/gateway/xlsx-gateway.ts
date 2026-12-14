import { createHash } from 'node:crypto'
import { closeSync, fsyncSync, openSync, writeFileSync } from 'node:fs'
import { rename, rm } from 'node:fs/promises'
import { basename, dirname, join } from 'node:path'

import JSZip from 'jszip'
import { assertZipInflatesWithinLimits } from '@seuoffice/zip-gate'

import type {
  CellState,
  ChangePlan,
  WorkbookSnapshot,
  WorksheetState,
} from '../domain/workbook.types'
import type {
  WorkbookChartEdit,
  WorkbookRichRun,
  WorkbookStyleEdit,
  WorkbookVisualEdit,
} from '../shared/edit-schemas'
import { spillsDynamicArray, withFutureFunctionMarkers } from './future-functions'
import { decodeXlsxEscapes, decodeXmlText, encodeXlsxEscapes } from './xlsx-escapes'
import {
  type ChartAdd,
  type DrawingAnchor,
  type ImageAdd,
  resolveRelTarget,
  type ShapeAdd,
} from './xlsx-drawing-add'
import { type TableArea, type TableStyleOptions } from './xlsx-table-add'
import { type TableEdit } from './xlsx-table-edit'
import type { PivotFilterDef } from '../domain/pivot-filters'
import { type PivotAddGrouping, type PivotAddRowLine, type PivotValueSpec } from './xlsx-pivot-add'
import type { SheetFilterState } from './xlsx-filter'
import { normalizeOoxmlPartPrefix } from './xlsx-namespace'
import { resolvedStyleEntries } from './xlsx-style-entries'
import { escapeRegExp } from './xlsx-sheets'
import type { SheetEditPlan, SheetElement } from './xlsx-sheets'
import { parseSheetElements } from './xlsx-sheets'
import type { StructuralOp } from './xlsx-structure'
import { type CfWireRule } from './xlsx-cf'
import { type DefinedNamesState } from './xlsx-defined-names'
import { type DvCellArea, type DvWireRule } from './xlsx-dv'
import { type SheetPageSetupState } from './xlsx-page-setup'
import { type ProtectedRangeState, type SheetProtectionWrite } from './xlsx-protection'
import { type WorkbookThemeState } from './xlsx-theme'
import { type SheetNote } from './xlsx-notes'
import {
  applyRedactionNameMirror,
  applyRedactionPart,
  recordedRedactionStates,
  rekeyRedactionStates,
  type SheetRedactionState,
} from './xlsx-redaction'
import { type SheetSparklineAddition } from './xlsx-sparkline'
import { type SlicerRemovalWrite, type SlicerControlWrite } from './xlsx-slicer'
import { type PivotRefreshUpdate } from './xlsx-pivot-expand'
import { type HyperlinkEdit } from './xlsx-hyperlinks'
import { inferWorksheetAddresses } from './xlsx-structure'

/** Shared with the CLI's pre-open check so both layers accept the same files. */
export const XLSX_ZIP_LIMITS = {
  maxParts: 10_000,
  maxPartBytes: 256 * 1024 * 1024,
  maxTotalBytes: 256 * 1024 * 1024,
} as const
const MAX_ENTRY_COUNT = XLSX_ZIP_LIMITS.maxParts
const MAX_UNCOMPRESSED_BYTES = XLSX_ZIP_LIMITS.maxTotalBytes
import { MAX_GRID_COLUMNS, MAX_GRID_ROWS } from '../shared/grid-bounds'
import { planWorkbookSave } from './xlsx-save-engine'

export { MAX_GRID_COLUMNS, MAX_GRID_ROWS }

export interface PackageEntry {
  readonly path: string
  readonly size: number
  readonly sha256: string
}

export interface XlsxMutation {
  readonly buffer: Buffer
  readonly touchedEntries: readonly string[]
  /// Entries intentionally dropped from the package (e.g. a stale calcChain).
  readonly removedEntries: readonly string[]
  /// Entries intentionally created (e.g. an added worksheet part).
  readonly addedEntries: readonly string[]
  readonly beforeEntries: readonly PackageEntry[]
  readonly afterEntries: readonly PackageEntry[]
}

export interface SheetStructuralOps {
  readonly sheetName: string
  readonly ops: readonly StructuralOp[]
}

export interface SheetHyperlinkEdits {
  readonly sheetName: string
  readonly edits: readonly HyperlinkEdit[]
}

export interface SheetCfState {
  readonly sheetName: string
  readonly rules: readonly CfWireRule[]
  /** add to the sheet's existing rules instead of replacing them */
  readonly append?: boolean
}

export interface SheetDvState {
  readonly sheetName: string
  readonly rules: readonly DvWireRule[]
  readonly append?: boolean
  /** append mode: ranges whose existing rule goes away */
  readonly remove?: readonly DvCellArea[]
}

export interface SheetProtectionState extends SheetProtectionWrite {
  readonly sheetName: string
}

/// Desired tab color as #RRGGBB; null removes the element.
export interface SheetTabColorState {
  readonly sheetName: string
  readonly color: string | null
}

/// Full allow-edit-range snapshot for one sheet ([] removes the element).
export interface SheetProtectedRangesState {
  readonly sheetName: string
  readonly ranges: readonly ProtectedRangeState[]
}

/// Recalculated cached values for formula cells: the engine already
/// computed them for the screen, and the save writes them into <v> so the file's
/// inputs and outputs agree even for readers without a formula engine
/// (openpyxl data_only, pandas, preview services).
/// `{ error }` is a result the engine typed as an error; a plain string is
/// text even when it spells one (`="#N/A"`).
export type FormulaCachedValue = string | number | boolean | null | { readonly error: string }

export interface SheetFormulaValues {
  readonly sheetName: string
  readonly cells: readonly {
    readonly row: number
    readonly column: number
    readonly value: FormulaCachedValue
  }[]
}

export interface ImportedXlsx {
  readonly snapshot: WorkbookSnapshot
  readonly sheetNamesById: Readonly<Record<string, string>>
}

export interface CellEdit {
  readonly sheetName: string
  readonly row: number
  readonly column: number
  /// false = style-only edit; the cell's stored content stays untouched.
  readonly writeValue: boolean
  readonly cell: CellState
  readonly style?: WorkbookStyleEdit | undefined
  /// Per-run styling for a rich-text string value.
  readonly rich?: readonly WorkbookRichRun[] | undefined
  /// Reset the cell to the default style (xf 0) before applying `style`.
  readonly styleReset?: boolean | undefined
}

export interface BulkConstantFill {
  readonly sheetName: string
  readonly startRow: number
  readonly endRow: number
  readonly startColumn: number
  readonly endColumn: number
  readonly value: string | number | boolean | null
}

/// Read access to the entries of a source package, independent of whether
/// the bytes live in an in-memory JSZip buffer or behind the sidecar.
export interface EntrySource {
  paths(): Promise<readonly string[]>
  has(path: string): Promise<boolean>
  readText(path: string): Promise<string>
  /// False when the entry is too large to load for patching (readText would
  /// fail). Absent means everything is patchable (in-memory sources).
  canPatch?(path: string): Promise<boolean>
  /// Whether the entry's decoded XML text contains `needle`; consulted only
  /// for entries that cannot be patched, to decide skip vs fail-closed.
  containsText?(path: string, needle: string): Promise<boolean>
  /// Drops a cached source string once the planner owns a newer transformed
  /// copy. Streaming sources use this to keep large worksheet saves bounded.
  releaseText?(path: string): void
}

/// The entry-level outcome of patch planning: what an assembler (in-memory
/// JSZip or the sidecar streaming writer) must replace, add, and drop.
export interface MutationPlan {
  readonly replaced: ReadonlyMap<string, string>
  readonly added: ReadonlyMap<string, string>
  /// Non-text entries (media bytes); disjoint from `added`.
  readonly addedBinary: ReadonlyMap<string, Uint8Array>
  readonly removedEntries: readonly string[]
  readonly addedEntries: readonly string[]
  readonly touchedEntries: readonly string[]
}

/// Overlay of pending edits on top of a read-only source package. Planning
/// code reads through the overlay so later stages see earlier rewrites.
class PackageEditor {
  private readonly overlay = new Map<string, string>()
  private readonly binaryOverlay = new Map<string, Uint8Array>()
  private readonly removed = new Set<string>()
  private readonly addedPaths = new Set<string>()

  constructor(private readonly source: EntrySource) {}

  async paths(): Promise<readonly string[]> {
    const base = (await this.source.paths()).filter((path) => !this.removed.has(path))
    return [...base, ...this.addedPaths, ...this.binaryOverlay.keys()]
  }

  async has(path: string): Promise<boolean> {
    if (this.removed.has(path)) return false
    if (this.overlay.has(path) || this.binaryOverlay.has(path)) return true
    return this.source.has(path)
  }

  async readText(path: string): Promise<string> {
    if (!this.removed.has(path)) {
      const pending = this.overlay.get(path)
      if (pending !== undefined) return pending
      if (await this.source.has(path)) return this.source.readText(path)
    }
    throw new Error(`Workbook is missing ${path}.`)
  }

  write(path: string, content: string): void {
    if (this.removed.has(path)) throw new Error(`Cannot write removed entry ${path}.`)
    this.overlay.set(path, content)
  }

  add(path: string, content: string): void {
    this.addedPaths.add(path)
    this.overlay.set(path, content)
  }

  addBinary(path: string, bytes: Uint8Array): void {
    if (this.removed.has(path)) throw new Error(`Cannot write removed entry ${path}.`)
    this.binaryOverlay.set(path, bytes)
  }

  remove(path: string): void {
    this.overlay.delete(path)
    if (!this.addedPaths.delete(path)) this.removed.add(path)
  }

  /// The entries dropped so far in this plan, for allocators that must not hand
  /// out a removed part's name again (paths() hides them by design).
  removedPaths(): readonly string[] {
    return [...this.removed]
  }

  async canPatch(path: string): Promise<boolean> {
    if (this.overlay.has(path)) return true
    return this.source.canPatch?.(path) ?? true
  }

  async containsText(path: string, needle: string): Promise<boolean> {
    const pending = this.overlay.get(path)
    if (pending !== undefined) return pending.includes(needle)
    if (!this.source.containsText) {
      throw new Error(`Cannot scan ${path} for references.`)
    }
    return this.source.containsText(path, needle)
  }

  releaseSourceText(path: string): void {
    this.source.releaseText?.(path)
  }

  toPlan(touchedEntries: ReadonlySet<string>): MutationPlan {
    const replaced = new Map<string, string>()
    const added = new Map<string, string>()
    for (const [path, content] of this.overlay) {
      if (this.addedPaths.has(path)) added.set(path, content)
      else replaced.set(path, content)
    }
    return {
      replaced,
      added,
      addedBinary: new Map(this.binaryOverlay),
      removedEntries: [...this.removed].sort(),
      addedEntries: [...this.addedPaths, ...this.binaryOverlay.keys()].sort(),
      touchedEntries: [...touchedEntries].sort(),
    }
  }
}

/**
 * The 1-based `cm` index of a cell-metadata record that means "dynamic
 * array" in this metadata part, or null when there is none. `rc t=` counts
 * metadataTypes from 1 in document order; rich values or in-cell images may
 * come first, so XLDAPR is looked up by name rather than assumed to be type 1.
 */
export function dynamicArrayCellMetaIndex(metadataXml: string): number | null {
  const types = [...metadataXml.matchAll(/<metadataType\b[^>]*\bname="([^"]*)"/g)].map((m) => m[1])
  const typeIndex = types.indexOf('XLDAPR') + 1
  if (typeIndex === 0) return null
  const cellMeta = /<cellMetadata\b[^>]*>([\s\S]*?)<\/cellMetadata>/.exec(metadataXml)?.[1]
  if (!cellMeta) return null
  const records = [...cellMeta.matchAll(/<bk\b[^>]*>([\s\S]*?)<\/bk>/g)]
  const at = records.findIndex((bk) => new RegExp(`<rc\\b[^>]*\\bt="${typeIndex}"`).test(bk[1]!))
  return at === -1 ? null : at + 1
}

export async function createBufferEntrySource(buffer: Buffer): Promise<EntrySource> {
  const zip = await loadSafeZip(buffer)
  return {
    paths: async () =>
      Object.entries(zip.files)
        .filter(([, file]) => !file.dir)
        .map(([path]) => path),
    has: async (path) => zip.file(path) !== null,
    readText: async (path) => normalizeOoxmlPartPrefix(await readTextEntry(zip, path)),
  }
}

/// In-memory assembler: applies a plan onto the source buffer with JSZip.
/// Every entry is recompressed, so it stays subject to the whole-package
/// decompression limit — the sidecar streaming assembler is the large-file
/// path.
export async function assembleWithJsZip(source: Buffer, plan: MutationPlan): Promise<XlsxMutation> {
  const zip = await loadSafeZip(source)
  const beforeEntries = await inventoryXlsx(source)
  for (const path of plan.removedEntries) zip.remove(path)
  for (const [path, content] of plan.replaced) zip.file(path, content, { createFolders: false })
  for (const [path, content] of plan.added) zip.file(path, content, { createFolders: false })
  for (const [path, bytes] of plan.addedBinary) zip.file(path, bytes, { createFolders: false })
  const buffer = await zip.generateAsync({
    type: 'nodebuffer',
    compression: 'DEFLATE',
    compressionOptions: { level: 6 },
  })
  return {
    buffer,
    touchedEntries: plan.touchedEntries,
    removedEntries: plan.removedEntries,
    addedEntries: plan.addedEntries,
    beforeEntries,
    afterEntries: await inventoryXlsx(buffer),
  }
}

export async function readBasicWorkbook(buffer: Buffer): Promise<ImportedXlsx> {
  const zip = await createBufferEntrySource(buffer)
  const workbookXml = await zip.readText('xl/workbook.xml')
  const sharedStrings = await readSharedStrings(zip)
  const sheets: WorksheetState[] = []
  const sheetNamesById: Record<string, string> = {}
  const sheetPattern = /<sheet\b((?:"[^"]*"|'[^']*'|[^>"'])*?)\/?>/g
  let match: RegExpExecArray | null
  while ((match = sheetPattern.exec(workbookXml)) !== null) {
    const attributes = match[1] ?? ''
    const name = readXmlAttribute(attributes, 'name')
    const sheetNumber = readXmlAttribute(attributes, 'sheetId')
    if (!name || !sheetNumber) continue
    const decodedName = decodeXmlText(name)
    const id = `sheet-${sheetNumber}`
    let worksheetXml: string
    try {
      worksheetXml = await zip.readText(await resolveWorksheetPath(zip, decodedName))
    } catch (error) {
      // a dangling relationship or missing part drops only this sheet;
      // malformed/escaping targets are security rejections and still abort
      if (isMissingPartError(error)) continue
      throw error
    }
    sheets.push({
      id,
      name: decodedName,
      cells: parseWorksheetCells(inferWorksheetAddresses(worksheetXml), sharedStrings),
    })
    sheetNamesById[id] = decodedName
  }
  if (sheets.length === 0) throw new Error('Workbook contains no readable worksheets.')
  return {
    snapshot: { revision: 0, sheets },
    sheetNamesById,
  }
}

/**
 * A worksheet read as plain text rows — the values as the file stores them.
 *
 * The editable model (readBasicWorkbook) keeps a formula as a formula and
 * drops the value Excel cached for it, which is the wrong answer for a reader
 * that wants the data itself: a data source (the recipient list of a mail
 * merge) holds what the file last calculated. So the cell's own <v> is what
 * this reads, exactly like the pivot source reader does.
 *
 * The first sheet is read unless a sheet is named. genoffice#2097.
 */
export async function readSheetRows(buffer: Buffer, sheetName?: string): Promise<string[][]> {
  const zip = await createBufferEntrySource(buffer)
  const workbookXml = await zip.readText('xl/workbook.xml')
  const sharedStrings = await readSharedStrings(zip)
  const name = sheetName ?? firstSheetName(workbookXml)
  const worksheetXml = await zip.readText(await resolveWorksheetPath(zip, name))
  const dateStyles = (await zip.has('xl/styles.xml'))
    ? dateStyleIndexes(await zip.readText('xl/styles.xml'))
    : new Set<number>()
  const date1904 = /<workbookPr\b[^>]*\bdate1904="(?:1|true)"/.test(workbookXml)
  return worksheetRows(worksheetXml, sharedStrings, { dateStyles, date1904 })
}

/** how a worksheet's numbers read as text */
interface RowTextOptions {
  /** cellXfs indexes whose number format is a date or a time */
  dateStyles: ReadonlySet<number>
  date1904: boolean
}

/** the built-in number formats that are dates or times (ECMA-376 18.8.30) */
const BUILTIN_DATE_FORMATS = new Set([
  14, 15, 16, 17, 18, 19, 20, 21, 22, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 45, 46, 47, 50, 51,
  52, 53, 54, 55, 56, 57, 58,
])

/** a custom format code is a date when a date token survives the literals and the colour/condition brackets */
export function isDateFormatCode(code: string): boolean {
  const bare = code
    .replace(/"[^"]*"/g, '')
    .replace(/\[[^\]]*\]/g, '')
    .replace(/\\./g, '')
  if (/[#0?@]/.test(bare) && !/[ymdh]/i.test(bare)) return false
  return /[ymdh]/i.test(bare) || /s/.test(bare)
}

/** the cellXfs indexes whose number format is a date or a time */
export function dateStyleIndexes(stylesXml: string): Set<number> {
  // Entries as the sidecar reads them: a wrapped (mc:AlternateContent) numFmt
  // or xf is one entry, read through its Fallback — a Choice branch may give
  // the same numFmtId another format code.
  const custom = new Set<number>()
  const numFmts = /<numFmts\b[^>]*>([\s\S]*?)<\/numFmts>/.exec(stylesXml)?.[1] ?? ''
  for (const numFmt of resolvedStyleEntries(numFmts, 'numFmt')) {
    const attributes = /^<numFmt\b([^>]*?)\/?>/.exec(numFmt)?.[1] ?? ''
    const id = Number(readXmlAttribute(attributes, 'numFmtId'))
    const code = decodeXmlText(readXmlAttribute(attributes, 'formatCode') ?? '')
    if (Number.isFinite(id) && isDateFormatCode(code)) custom.add(id)
  }
  const out = new Set<number>()
  const cellXfs = /<cellXfs\b[^>]*>([\s\S]*?)<\/cellXfs>/.exec(stylesXml)?.[1] ?? ''
  for (const [index, xf] of resolvedStyleEntries(cellXfs, 'xf').entries()) {
    const id = Number(readXmlAttribute(/^<xf\b([^>]*?)\/?>/.exec(xf)?.[1] ?? '', 'numFmtId'))
    if (BUILTIN_DATE_FORMATS.has(id) || custom.has(id)) out.add(index)
  }
  return out
}

/** an Excel serial as ISO text: the date, and the time when the serial carries one */
export function serialDateText(serial: number, date1904: boolean): string {
  const epoch = date1904 ? Date.UTC(1904, 0, 1) : Date.UTC(1899, 11, 30)
  const ms = Math.round((serial + (!date1904 && serial < 60 ? 1 : 0)) * 86_400_000)
  const date = new Date(epoch + ms)
  if (Number.isNaN(date.getTime())) return String(serial)
  const iso = date.toISOString()
  const dayPart = iso.slice(0, 10)
  const timePart = iso.slice(11, 19)
  if (serial < 1) return timePart
  return timePart === '00:00:00' ? dayPart : `${dayPart} ${timePart}`
}

/** the name of the first sheet in workbook.xml */
function firstSheetName(workbookXml: string): string {
  const sheetPattern = /<sheet\b((?:"[^"]*"|'[^']*'|[^>"'])*?)\/?>/g
  const match = sheetPattern.exec(workbookXml)
  const name = match ? readXmlAttribute(match[1] ?? '', 'name') : undefined
  if (!name) throw new Error('Workbook contains no readable worksheets.')
  return decodeXmlText(name)
}

/** the zero-based column an A1 address names */
function columnIndexOf(address: string): number {
  const match = /^\$?([A-Z]+)\$?[0-9]+$/.exec(address)
  if (!match) return -1
  let column = 0
  for (const character of match[1]!) column = column * 26 + character.charCodeAt(0) - 64
  return column - 1
}

/** the text of one cell, whatever the file stored it as */
function cellText(
  body: string,
  type: string | undefined,
  sharedStrings: readonly string[],
  asDate = false,
  date1904 = false,
): string {
  if (type === 'inlineStr') {
    return [...body.matchAll(/<t(?:\s[^>]*)?>([\s\S]*?)<\/t>/g)]
      .map((textMatch) => decodeCellText(textMatch[1] ?? ''))
      .join('')
  }
  const rawValue = /<v(?:\s[^>]*)?>([\s\S]*?)<\/v>/.exec(body)?.[1]
  if (rawValue === undefined) return ''
  if (type === 's') return sharedStrings[Number(rawValue)] ?? ''
  if (type === 'str') return decodeCellText(rawValue)
  if (type === 'b') return rawValue === '1' ? 'TRUE' : 'FALSE'
  // a number keeps the file's own spelling, except that a date-formatted
  // cell reads as a date, not as the serial the file holds
  const text = decodeCellText(rawValue)
  if (asDate && (type === undefined || type === 'n')) {
    const serial = Number(text)
    if (Number.isFinite(serial)) return serialDateText(serial, date1904)
  }
  return text
}

/** the rows of a worksheet, in file order; a row that is not there is empty */
function worksheetRows(
  worksheetXml: string,
  sharedStrings: readonly string[],
  options: RowTextOptions = { dateStyles: new Set(), date1904: false },
): string[][] {
  const rows: string[][] = []
  const rowPattern = /<row\b([^>]*)>([\s\S]*?)<\/row>/g
  let rowMatch: RegExpExecArray | null
  while ((rowMatch = rowPattern.exec(worksheetXml)) !== null) {
    const rowNumber = Number(readXmlAttribute(rowMatch[1] ?? '', 'r'))
    const rowIndex = Number.isFinite(rowNumber) && rowNumber > 0 ? rowNumber - 1 : rows.length
    const cells: string[] = []
    const cellPattern = /<c\b([^>]*?)(?:\/>|>([\s\S]*?)<\/c>)/g
    let cellMatch: RegExpExecArray | null
    while ((cellMatch = cellPattern.exec(rowMatch[2] ?? '')) !== null) {
      const attributes = cellMatch[1] ?? ''
      const address = readXmlAttribute(attributes, 'r')
      const column = address ? columnIndexOf(address) : cells.length
      if (column < 0) continue
      const style = Number(readXmlAttribute(attributes, 's'))
      const value = cellText(
        cellMatch[2] ?? '',
        readXmlAttribute(attributes, 't'),
        sharedStrings,
        options.dateStyles.has(style),
        options.date1904,
      )
      while (cells.length < column) cells.push('')
      cells[column] = value
    }
    while (rows.length < rowIndex) rows.push([])
    rows[rowIndex] = cells
  }
  return rows
}

export async function inventoryXlsx(buffer: Buffer): Promise<readonly PackageEntry[]> {
  const zip = await loadSafeZip(buffer)
  const entries: PackageEntry[] = []
  let totalSize = 0
  for (const [path, file] of Object.entries(zip.files)) {
    if (file.dir) continue
    const bytes = await file.async('nodebuffer')
    totalSize += bytes.length
    if (totalSize > MAX_UNCOMPRESSED_BYTES) {
      throw new Error('Workbook exceeds the uncompressed size limit.')
    }
    entries.push({ path, size: bytes.length, sha256: sha256(bytes) })
  }
  return entries.sort((left, right) => left.path.localeCompare(right.path))
}

export async function applyPlanToXlsx(
  source: Buffer,
  plan: ChangePlan,
  sheetNamesById: Readonly<Record<string, string>>,
): Promise<XlsxMutation> {
  const pkg = new PackageEditor(await createBufferEntrySource(source))
  const touchedEntries = new Set<string>()

  const workbookPath = 'xl/workbook.xml'
  const fileWorkbookXml = await pkg.readText(workbookPath)
  for (const rename of plan.sheetRenames) {
    const workbookXml = await pkg.readText(workbookPath)
    const currentName = sheetNamesById[rename.sheetId]
    if (!currentName) throw new Error(`Missing XLSX sheet mapping for ${rename.sheetId}.`)
    if (currentName !== rename.before)
      throw new Error(`Sheet ${rename.sheetId} no longer has the expected name.`)
    pkg.write(workbookPath, replaceSheetName(workbookXml, currentName, rename.after))
    touchedEntries.add(workbookPath)
  }
  // A change plan knows nothing of the withheld cells, and the part names
  // them by sheet: a rename has to take the marks along or they are orphaned.
  const recorded =
    plan.sheetRenames.length > 0 ? await recordedRedactionStates(pkg, fileWorkbookXml) : null
  if (recorded !== null) {
    const rekeyed = rekeyRedactionStates(
      recorded,
      plan.sheetRenames.map((rename) => ({ sheetName: rename.before, newName: rename.after })),
      [],
    )
    await applyRedactionPart(pkg, touchedEntries, rekeyed)
    const renamedXml = await pkg.readText(workbookPath)
    pkg.write(
      workbookPath,
      applyRedactionNameMirror(
        renamedXml,
        rekeyed,
        parseSheetElements(renamedXml).map((sheet) => sheet.name),
      ),
    )
  }

  for (const change of plan.cellChanges) {
    const sheetName = sheetNamesById[change.sheetId]
    if (!sheetName) throw new Error(`Missing XLSX sheet mapping for ${change.sheetId}.`)
    if (!isGridCellAddress(change.address)) {
      throw new Error(`Invalid cell address: ${change.address}`)
    }
    const worksheetPath = await resolveWorksheetPath(pkg, sheetName)
    const worksheetXml = inferWorksheetAddresses(await pkg.readText(worksheetPath))
    const actualCell = parseCell(worksheetXml, change.address)
    if (!cellsEqual(actualCell, change.before)) {
      throw new Error(`${sheetName}!${change.address} no longer has the expected content.`)
    }
    pkg.write(worksheetPath, patchCell(worksheetXml, change.address, change.after))
    touchedEntries.add(worksheetPath)
  }

  return assembleWithJsZip(source, pkg.toPlan(touchedEntries))
}

/// Save path for user edits on streamed workbooks. Unlike applyPlanToXlsx
/// there is no per-cell before-check: the caller gates on the whole-file
/// SHA-256 recorded at open time, which the streamed originals came from.
export async function applyCellEditsToXlsx(
  source: Buffer,
  edits: readonly CellEdit[],
  structuralOps: readonly SheetStructuralOps[] = [],
  chartEdits: readonly WorkbookChartEdit[] = [],
  sheetPlan?: SheetEditPlan,
  filterStates: readonly SheetFilterState[] = [],
  hyperlinkEdits: readonly SheetHyperlinkEdits[] = [],
  cfStates: readonly SheetCfState[] = [],
  dvStates: readonly SheetDvState[] = [],
  sheetProtections: readonly SheetProtectionState[] = [],
  definedNamesState: DefinedNamesState | null = null,
  pageSetupStates: readonly SheetPageSetupState[] = [],
  noteStates: readonly SheetNoteState[] = [],
  formulaValues: readonly SheetFormulaValues[] = [],
  redactionStates: readonly SheetRedactionState[] | null = null,
): Promise<XlsxMutation> {
  const plan = await planCellEditsToXlsx(
    await createBufferEntrySource(source),
    edits,
    structuralOps,
    chartEdits,
    sheetPlan,
    filterStates,
    hyperlinkEdits,
    cfStates,
    dvStates,
    sheetProtections,
    definedNamesState,
    [],
    pageSetupStates,
    noteStates,
    [],
    [],
    [],
    [],
    [],
    [],
    formulaValues,
    // The slots between formulaValues and redactionStates (theme, workbook
    // protection, protected ranges, bulk fills, tab colours, table edits,
    // cell images, external-link ops) are features this wrapper does not
    // expose. They must stay positional: planCellEditsToXlsx takes one long
    // ordered list, so inserting a placeholder here shifts nothing — but
    // dropping one would silently re-target every later argument, a table
    // edit included.
    null,
    null,
    [],
    [],
    [],
    [],
    [],
    null,
    redactionStates,
  )
  return assembleWithJsZip(source, plan)
}

export interface SheetNoteState {
  readonly sheetName: string
  readonly notes: readonly SheetNote[]
}

export interface SheetVisualAddition {
  readonly sheetName: string
  readonly anchor: DrawingAnchor
  readonly chart?: ChartAdd | undefined
  readonly shape?: ShapeAdd | undefined
  readonly image?: ImageAdd | undefined
}

/// One session-created picture in a cell ("Place in Cell"): the save writes
/// its media and rich-value parts and marks the host cell.
export interface SheetCellImageAddition {
  readonly sheetName: string
  readonly row: number
  readonly column: number
  readonly mediaType: 'image/png' | 'image/jpeg' | 'image/gif'
  readonly base64: string
}

export interface SheetTableAddition {
  readonly sheetName: string
  readonly area: TableArea
  readonly name: string
  readonly columnNames: readonly string[]
  readonly style?: string | undefined
  readonly bandedRows: boolean
  readonly options?: TableStyleOptions | undefined
}

export interface SheetTableEdit extends Omit<TableEdit, 'worksheetPath'> {
  readonly sheetName: string
}

export interface SheetPivotAddition {
  /// Sheet that receives the pivot output.
  readonly sheetName: string
  readonly sourceSheetName: string
  readonly sourceArea: TableArea
  readonly location: TableArea
  readonly name: string
  readonly fieldNames: readonly string[]
  /// Indices into fieldNames for the row dimension levels (outer → inner).
  readonly rowFieldIndices: readonly number[]
  readonly columnFieldIndex?: number | undefined
  /// Indices into fieldNames for report-filter (page) fields, their member
  /// lists, and the selected member per field (see PivotAddition).
  readonly pageFieldIndices?: readonly number[] | undefined
  readonly pageLevelItems?: readonly (readonly string[])[] | undefined
  readonly pageItems?: readonly (number | null)[] | undefined
  /// Deduplicated members of the level-0 row field; with multiple levels this
  /// equals rowLevelItems[0].
  readonly rowItems: readonly string[]
  /// Deduplicated member lists per row level (required for multi-level rows, see
  /// PivotAddition).
  readonly rowLevelItems?: readonly (readonly string[])[] | undefined
  /// Row-by-row layout of the output data rows (required for multi-level rows,
  /// see PivotAddition).
  readonly rowLines?: readonly PivotAddRowLine[] | undefined
  readonly columnItems?: readonly string[] | undefined
  /// Multi-level columns: column dimension field indices (outer first; takes
  /// precedence over columnFieldIndex when provided).
  readonly columnFieldIndices?: readonly number[] | undefined
  /// Deduplicated member lists per column level (required with ≥2 column levels,
  /// see PivotAddition).
  readonly colLevelItems?: readonly (readonly string[])[] | undefined
  /// Column-by-column layout of the output data columns (excluding the trailing
  /// grand-total column; required with ≥2 column levels).
  readonly colLines?: readonly PivotAddRowLine[] | undefined
  /// Grouping rules for dimension fields (date/numeric ranges), see PivotAddition.
  readonly groupings?: readonly PivotAddGrouping[] | undefined
  /// Value/label filters plus the filtered-out hidden members, see PivotAddition.
  readonly filters?: readonly PivotFilterDef[] | undefined
  readonly rowHiddenItems?: readonly (readonly number[])[] | undefined
  readonly colHiddenItems?: readonly (readonly number[])[] | undefined
  readonly values: readonly PivotValueSpec[]
}

export type { PivotRefreshUpdate } from './xlsx-pivot-expand'
export { PivotExpandError } from './xlsx-pivot-expand'
export type { SheetSparklineAddition } from './xlsx-sparkline'
export {
  SlicerAddError,
  parseSlicerState,
  SLICER_REL_TYPE,
  type SlicerPartState,
} from './xlsx-slicer'

/// Renderer-facing slicer state: control writes addressed by sheet NAME (the
/// main process resolves the session's sheet ids; the planner resolves the
/// worksheet part), part paths are package-absolute. `removals` come from
/// controls the session restored from the file and then deleted — file
/// slicers outside the session's knowledge are never touched, so an
/// unreadable foreign slicer survives a save.
export type SheetSlicerAddition = Omit<SlicerControlWrite, 'worksheetPath'> & {
  readonly sheetName: string
}
export interface SheetSlicerState {
  readonly slicers: readonly SheetSlicerAddition[]
  readonly removals: readonly SlicerRemovalWrite[]
}

/// Breaks and retargets of the workbook's external links, resolved on the
/// final entry contents this save produces. `broken` lists the 1-based `[n]`
/// positions in `<externalReferences>`; their formulas become literals, their
/// parts disappear, surviving `[m]` indices renumber. A `retargets` entry
/// repoints one link's source path — formulas, sheet names and cached values
/// stay, so values keep coming from the cache until the next update. Both
/// lists are read in original index space (a retarget names the link as it
/// is before any break of this save).
export interface ExternalLinkOps {
  readonly broken: readonly number[]
  readonly retargets: readonly { readonly index: number; readonly target: string }[]
}

/// Assembler-independent planning: computes the patched entry contents for a
/// set of edits without materializing the output archive. The planner is the
/// Rust crate the desktop shell links (crates/xlsx-save-planner), run in the
/// wasm engine (`xlsx-save-engine.ts`): start the engine before saving.
export async function planCellEditsToXlsx(
  source: EntrySource,
  edits: readonly CellEdit[],
  structuralOps: readonly SheetStructuralOps[] = [],
  chartEdits: readonly WorkbookChartEdit[] = [],
  sheetPlan?: SheetEditPlan,
  filterStates: readonly SheetFilterState[] = [],
  hyperlinkEdits: readonly SheetHyperlinkEdits[] = [],
  cfStates: readonly SheetCfState[] = [],
  dvStates: readonly SheetDvState[] = [],
  sheetProtections: readonly SheetProtectionState[] = [],
  definedNamesState: DefinedNamesState | null = null,
  visualAdditions: readonly SheetVisualAddition[] = [],
  pageSetupStates: readonly SheetPageSetupState[] = [],
  noteStates: readonly SheetNoteState[] = [],
  tableAdditions: readonly SheetTableAddition[] = [],
  pivotAdditions: readonly SheetPivotAddition[] = [],
  pivotCacheRefreshPaths: readonly string[] = [],
  pivotRefreshUpdates: readonly PivotRefreshUpdate[] = [],
  visualEdits: readonly WorkbookVisualEdit[] = [],
  sparklineAdditions: readonly SheetSparklineAddition[] = [],
  formulaValues: readonly SheetFormulaValues[] = [],
  themeState: WorkbookThemeState | null = null,
  workbookProtectionState: { readonly lockStructure: boolean } | null = null,
  protectedRangeStates: readonly SheetProtectedRangesState[] = [],
  bulkConstantFills: readonly BulkConstantFill[] = [],
  tabColorStates: readonly SheetTabColorState[] = [],
  tableEdits: readonly SheetTableEdit[] = [],
  cellImageAdditions: readonly SheetCellImageAddition[] = [],
  externalLinkOps: ExternalLinkOps | null = null,
  // Last, deliberately: every caller written against an older order would
  // otherwise see `tabColorStates` or a cell image land here and a parsed
  // table edit parsed as a tab colour.
  redactionStates: readonly SheetRedactionState[] | null = null,
  // Truly last (same positional hazard): a nullable object after two array
  // defaults would silently swallow an older caller's array.
  slicerState: SheetSlicerState | null = null,
): Promise<MutationPlan> {
  return planWorkbookSave(source, {
    edits,
    structuralOps,
    chartEdits,
    sheetPlan,
    filterStates,
    hyperlinkEdits,
    cfStates,
    dvStates,
    sheetProtections,
    definedNamesState,
    visualAdditions,
    pageSetupStates,
    noteStates,
    tableAdditions,
    pivotAdditions,
    pivotCacheRefreshPaths,
    pivotRefreshUpdates,
    visualEdits,
    sparklineAdditions,
    formulaValues,
    themeState,
    workbookProtectionState,
    protectedRangeStates,
    bulkConstantFills,
    tabColorStates,
    tableEdits,
    cellImageAdditions,
    externalLinkOps,
    redactionStates,
    slicerState,
  })
}

/// Fails closed when a mutation altered any package entry it did not intend
/// to touch, or dropped/created entries beyond the declared removals and
/// additions.
export function assertOnlyTouchedEntriesChanged(mutation: XlsxMutation): void {
  const touched = new Set(mutation.touchedEntries)
  const removed = new Set(mutation.removedEntries)
  const added = new Set(mutation.addedEntries)
  const before = new Set(mutation.beforeEntries.map((entry) => entry.path))
  const after = new Map(mutation.afterEntries.map((entry) => [entry.path, entry.sha256]))
  if (mutation.beforeEntries.length !== mutation.afterEntries.length + removed.size - added.size) {
    throw new Error('Saving would change the workbook package structure — aborted.')
  }
  for (const entry of mutation.beforeEntries) {
    const afterHash = after.get(entry.path)
    if (afterHash === undefined) {
      if (removed.has(entry.path)) continue
      throw new Error(`Saving would drop ${entry.path} — aborted.`)
    }
    if (removed.has(entry.path)) {
      throw new Error(`Saving should have removed ${entry.path} but did not — aborted.`)
    }
    if (!touched.has(entry.path) && afterHash !== entry.sha256) {
      throw new Error(`Saving would unexpectedly modify ${entry.path} — aborted.`)
    }
  }
  for (const path of added) {
    if (before.has(path)) {
      throw new Error(`Saving should have created ${path} but it already existed — aborted.`)
    }
    if (!after.has(path)) {
      throw new Error(`Saving should have created ${path} but did not — aborted.`)
    }
  }
  for (const entry of mutation.afterEntries) {
    if (!before.has(entry.path) && !added.has(entry.path)) {
      throw new Error(`Saving would unexpectedly create ${entry.path} — aborted.`)
    }
  }
}

export function toA1Address(row: number, column: number): string {
  if (!Number.isInteger(row) || row < 0 || !Number.isInteger(column) || column < 0) {
    throw new Error(`Invalid cell coordinates: ${row},${column}`)
  }
  let letters = ''
  let remaining = column + 1
  while (remaining > 0) {
    remaining -= 1
    letters = String.fromCharCode(65 + (remaining % 26)) + letters
    remaining = Math.floor(remaining / 26)
  }
  return `${letters}${row + 1}`
}

/**
 * Flush a freshly written file before it is renamed into place. The handle
 * must be writable — Windows' FlushFileBuffers rejects read-only handles
 * with EPERM (#356) — and the flush is best-effort on top of that: inside
 * cloud-sync folders (OneDrive/Dropbox) or under AV locks, reopening or
 * syncing can still be refused with EPERM/EACCES/EBUSY. The bytes are
 * already written at this point, so a refused flush only weakens crash
 * durability and must not fail the save itself.
 */
export async function syncFileBestEffort(path: string): Promise<void> {
  const tolerated = (error: unknown) =>
    ['EPERM', 'EACCES', 'EBUSY', 'EINVAL', 'ENOSYS'].includes(
      (error as NodeJS.ErrnoException).code ?? '',
    )
  let descriptor: number
  try {
    descriptor = openSync(path, 'r+')
  } catch (error: unknown) {
    if (tolerated(error)) return
    throw error
  }
  try {
    fsyncSync(descriptor)
  } catch (error: unknown) {
    if (!tolerated(error)) throw error
  } finally {
    closeSync(descriptor)
  }
}

export async function writeXlsxAtomically(path: string, buffer: Buffer): Promise<void> {
  const temporaryPath = join(dirname(path), `${basename(path)}.${crypto.randomUUID()}.tmp`)
  try {
    writeFileSync(temporaryPath, buffer, { flag: 'wx' })
    await syncFileBestEffort(temporaryPath)
    await rename(temporaryPath, path)
  } catch (error: unknown) {
    await rm(temporaryPath, { force: true })
    throw error
  }
}

export function sha256(input: Buffer | string): string {
  return createHash('sha256').update(input).digest('hex')
}

/// Package-relative form of a ZIP entry name, null when it escapes the root.
/// '\' separators, a leading '/' and empty segments are producer quirks Excel
/// tolerates (genoffice#196 shipped `/xl/workbook.xml`); folding them keeps
/// lookups and the saved package on conformant names.
function canonicalEntryName(raw: string): string | null {
  if (raw.includes('\0')) return null
  const segments: string[] = []
  for (const segment of raw.split(/[/\\]/)) {
    if (segment === '' || segment === '.') continue
    if (segment === '..') {
      if (segments.pop() === undefined) return null
      continue
    }
    segments.push(segment)
  }
  const name = segments.join('/')
  return name && /[/\\]$/.test(raw) ? `${name}/` : name
}

async function loadSafeZip(buffer: Buffer): Promise<JSZip> {
  // Metered gate first: a forged central directory must not reach JSZip.
  await assertZipInflatesWithinLimits(buffer, XLSX_ZIP_LIMITS)
  const zip = await JSZip.loadAsync(buffer, { checkCRC32: true })
  const paths = Object.keys(zip.files)
  if (paths.length > MAX_ENTRY_COUNT) throw new Error('Workbook contains too many ZIP entries.')
  // Snapshot first: removing a folder entry such as "/" drops its children too.
  const files = paths.map((path) => [path, zip.files[path]] as const)
  for (const [path, file] of files) {
    const canonical = canonicalEntryName(path)
    if (canonical === null) throw new Error('Workbook contains an unsafe ZIP path.')
    if (canonical === path) continue
    zip.remove(path)
    if (file && !file.dir && canonical && !zip.files[canonical]) {
      zip.file(canonical, await file.async('nodebuffer'), { createFolders: false, date: file.date })
    }
  }
  return zip
}

async function readTextEntry(zip: JSZip, path: string): Promise<string> {
  const entry = zip.file(path)
  if (!entry) throw new Error(`Workbook is missing ${path}.`)
  return entry.async('text')
}

/// Attribute order and entity encoding in <sheet> elements vary by producer,
/// so never pattern-match the serialized XML for a name — parse each element
/// and compare decoded names instead (issue #10: valid workbooks failed to
/// save because r:id preceded name, or the name used numeric char refs).
function findSheetElement(workbookXml: string, sheetName: string): SheetElement | undefined {
  return parseSheetElements(workbookXml).find((element) => element.name === sheetName)
}

function isMissingPartError(error: unknown): boolean {
  return error instanceof Error && /was not found\.|Workbook is missing /.test(error.message)
}

async function resolveWorksheetPath(
  reader: Pick<EntrySource, 'readText'>,
  sheetName: string,
): Promise<string> {
  const workbookXml = await reader.readText('xl/workbook.xml')
  const relationshipId = findSheetElement(workbookXml, sheetName)?.relationshipId
  if (relationshipId === undefined)
    throw new Error(`Sheet "${sheetName}" was not found in workbook.xml.`)

  const relationshipsXml = await reader.readText('xl/_rels/workbook.xml.rels')
  // Two-step lookup: attribute order varies by producer (openpyxl puts
  // Target before Id), so never assume Id precedes Target.
  const relationshipXml = new RegExp(
    `<Relationship\\b[^>]*\\bId="${escapeRegExp(relationshipId)}"[^>]*/?>`,
  ).exec(relationshipsXml)?.[0]
  const targetMatch =
    relationshipXml === undefined ? undefined : /\bTarget="([^"]+)"/.exec(relationshipXml)?.[1]
  if (!targetMatch) throw new Error(`Relationship ${relationshipId} was not found.`)
  const target = decodeXmlText(targetMatch).replace(/^\/?xl\//, '')
  return resolveRelTarget('xl/workbook.xml', target)
}

function replaceSheetName(workbookXml: string, before: string, after: string): string {
  const element = findSheetElement(workbookXml, before)
  if (!element) throw new Error(`Sheet "${before}" was not found.`)
  const renamedXml = element.xml.replace(
    /(\bname=")[^"]*(")/,
    (_match, prefix: string, suffix: string) => `${prefix}${escapeXmlAttribute(after)}${suffix}`,
  )
  return workbookXml.replace(element.xml, () => renamedXml)
}

function patchCell(worksheetXml: string, address: string, cell: CellState): string {
  // Lazy trailing attributes: greedy `[^>]*` swallows the "/" of a
  // self-closing <c/>, so `/>` never matches and the match runs on to the
  // next </c>, taking the sibling cell with it.
  const cellPattern = new RegExp(
    `<c\\b[^>]*?\\br="${escapeRegExp(address)}"[^>]*?(?:/>|>[\\s\\S]*?</c>)`,
  )
  const replacement = serializeCell(address, cell)
  if (cellPattern.test(worksheetXml)) {
    return worksheetXml.replace(cellPattern, replacement)
  }
  if (replacement === '') return worksheetXml

  const rowNumber = address.match(/[1-9][0-9]*$/)?.[0]
  if (!rowNumber) throw new Error(`Invalid cell address: ${address}`)
  const rowPattern = new RegExp(
    `<row\\b([^>]*?\\br="${rowNumber}"[^>]*?)(?:/>|>([\\s\\S]*?)</row>)`,
  )
  const row = rowPattern.exec(worksheetXml)
  if (row) {
    return worksheetXml.replace(
      rowPattern,
      () => `<row${row[1] ?? ''}>${row[2] ?? ''}${replacement}</row>`,
    )
  }
  const newRow = `<row r="${rowNumber}">${replacement}</row>`
  if (worksheetXml.includes('</sheetData>')) {
    return worksheetXml.replace('</sheetData>', () => `${newRow}</sheetData>`)
  }
  const emptySheetData = /<sheetData\s*\/>/
  if (emptySheetData.test(worksheetXml)) {
    return worksheetXml.replace(emptySheetData, () => `<sheetData>${newRow}</sheetData>`)
  }
  throw new Error('Worksheet has no sheetData element.')
}

function formulaXml(address: string, formula: string, arrayRef?: string): string {
  const text = escapeXmlText(withFutureFunctionMarkers(formula))
  // An existing array extent wins over the spill heuristic, which can only
  // guess the master's own address.
  const ref = arrayRef ?? (spillsDynamicArray(formula) ? address : undefined)
  return ref === undefined ? `<f>${text}</f>` : `<f t="array" ref="${ref}">${text}</f>`
}

function serializeCell(address: string, cell: CellState): string {
  if (cell.formula) {
    return `<c r="${address}">${formulaXml(address, cell.formula.slice(1))}</c>`
  }
  if (cell.value === null) return ''
  if (typeof cell.value === 'string') {
    return `<c r="${address}" t="inlineStr"><is><t xml:space="preserve">${escapeCellText(cell.value)}</t></is></c>`
  }
  if (typeof cell.value === 'boolean') {
    return `<c r="${address}" t="b"><v>${cell.value ? 1 : 0}</v></c>`
  }
  if (!Number.isFinite(cell.value)) {
    return `<c r="${address}" t="inlineStr"><is><t xml:space="preserve">${escapeCellText(String(cell.value))}</t></is></c>`
  }
  return `<c r="${address}"><v>${cell.value}</v></c>`
}

function parseCell(worksheetXml: string, address: string): CellState {
  const cellPattern = new RegExp(`<c\\b([^>]*?)\\br="${address}"([^>]*?)(?:/>|>([\\s\\S]*?)</c>)`)
  const match = cellPattern.exec(worksheetXml)
  if (!match) return { value: null }
  const attributes = `${match[1] ?? ''}${match[2] ?? ''}`
  const body = match[3] ?? ''
  const formula = /<f(?:\s[^>]*[^/>])?>([\s\S]*?)<\/f>/.exec(body)?.[1]
  if (formula !== undefined) return { value: null, formula: `=${decodeXmlText(formula)}` }
  const type = /\bt="([^"]+)"/.exec(attributes)?.[1]
  if (type === 's') throw new Error(`Shared-string cell ${address} is not writable in this PoC.`)
  if (type === 'inlineStr') {
    const text = /<t(?:\s[^>]*)?>([\s\S]*?)<\/t>/.exec(body)?.[1] ?? ''
    return { value: decodeCellText(text) }
  }
  const rawValue = /<v(?:\s[^>]*)?>([\s\S]*?)<\/v>/.exec(body)?.[1]
  if (rawValue === undefined) return { value: null }
  if (type === 'b') return { value: rawValue === '1' }
  const numericValue = Number(rawValue)
  if (!Number.isFinite(numericValue))
    throw new Error(`Cell ${address} has an unsupported numeric value.`)
  return { value: numericValue }
}

function parseWorksheetCells(
  worksheetXml: string,
  sharedStrings: readonly string[],
): Readonly<Record<string, CellState>> {
  const cells: Record<string, CellState> = {}
  const cellPattern = /<c\b([^>]*?)(?:\/>|>([\s\S]*?)<\/c>)/g
  let match: RegExpExecArray | null
  while ((match = cellPattern.exec(worksheetXml)) !== null) {
    const attributes = match[1] ?? ''
    const address = readXmlAttribute(attributes, 'r')
    if (!address || !isGridCellAddress(address)) continue
    const body = match[2] ?? ''
    const formula = /<f(?:\s[^>]*[^/>])?>([\s\S]*?)<\/f>/.exec(body)?.[1]
    if (formula !== undefined) {
      cells[address] = { value: null, formula: `=${decodeXmlText(formula)}` }
      continue
    }
    const type = readXmlAttribute(attributes, 't')
    if (type === 'inlineStr') {
      const text = [...body.matchAll(/<t(?:\s[^>]*)?>([\s\S]*?)<\/t>/g)]
        .map((textMatch) => decodeCellText(textMatch[1] ?? ''))
        .join('')
      cells[address] = { value: text }
      continue
    }
    const rawValue = /<v(?:\s[^>]*)?>([\s\S]*?)<\/v>/.exec(body)?.[1]
    if (rawValue === undefined) {
      cells[address] = { value: null }
    } else if (type === 's') {
      const index = Number(rawValue)
      cells[address] = { value: sharedStrings[index] ?? '' }
    } else if (type === 'b') {
      cells[address] = { value: rawValue === '1' }
    } else if (type === 'str') {
      cells[address] = { value: decodeCellText(rawValue) }
    } else {
      const numericValue = Number(rawValue)
      cells[address] = {
        value: Number.isFinite(numericValue) ? numericValue : decodeXmlText(rawValue),
      }
    }
  }
  return cells
}

async function readSharedStrings(source: EntrySource): Promise<readonly string[]> {
  if (!(await source.has('xl/sharedStrings.xml'))) return []
  const xml = await source.readText('xl/sharedStrings.xml')
  return parseSharedStringsXml(xml)
}

export function parseSharedStringsXml(xml: string): string[] {
  return [...xml.matchAll(/<si(?:\s[^>]*)?>([\s\S]*?)<\/si>/g)].map((itemMatch) =>
    [...(itemMatch[1] ?? '').matchAll(/<t(?:\s[^>]*)?>([\s\S]*?)<\/t>/g)]
      .map((textMatch) => decodeCellText(textMatch[1] ?? ''))
      .join(''),
  )
}

/** Cell addresses outside the Excel grid cannot exist in a valid file; skip them. Exported for tests. */
export function isGridCellAddress(address: string): boolean {
  const match = /^([A-Z]{1,3})([1-9][0-9]{0,6})$/.exec(address)
  if (!match) return false
  const row = Number(match[2])
  if (row > MAX_GRID_ROWS) return false
  let column = 0
  for (const character of match[1]!) {
    column = column * 26 + character.charCodeAt(0) - 64
  }
  return column <= MAX_GRID_COLUMNS
}

function cellsEqual(left: CellState, right: CellState): boolean {
  return left.value === right.value && left.formula === right.formula
}

function escapeXmlText(input: string): string {
  return input.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
}

function escapeCellText(input: string): string {
  return escapeXmlText(encodeXlsxEscapes(input))
}

/// Mirrors the sidecar: raw CRLF folds first so `_x000D_` + LF (Excel's CR LF)
/// ends up as one line break.
function decodeCellText(input: string): string {
  const text = decodeXmlText(input).replace(/\r\n?/g, '\n')
  return decodeXlsxEscapes(text).replace(/\r\n?/g, '\n')
}

function escapeXmlAttribute(input: string): string {
  return escapeXmlText(input).replaceAll('"', '&quot;').replaceAll("'", '&apos;')
}

function readXmlAttribute(attributes: string, name: string): string | undefined {
  return new RegExp(`(?:^|\\s)${escapeRegExp(name)}="([^"]*)"`).exec(attributes)?.[1]
}
