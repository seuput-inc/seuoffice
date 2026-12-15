import JSZip from 'jszip'

import {
  planCellEditsToXlsx,
  type EntrySource,
  type MutationPlan,
} from '../../src/gateway/xlsx-gateway'

/**
 * Runs a save through the public planner (`planCellEditsToXlsx`, the Rust
 * planner in the wasm engine) over a package held in memory, and reads back
 * what the save wrote. Tests name the request's fields instead of counting
 * the planner's thirty positional parameters.
 *
 * `book` builds the small package most tests need: a workbook, one or more
 * worksheets, an optional stylesheet and any extra parts.
 */

type PlanParameters = Parameters<typeof planCellEditsToXlsx>

/** The fields of a save, by the names `planCellEditsToXlsx` gives its parameters. */
export interface SaveRequest {
  readonly edits?: PlanParameters[1]
  readonly structuralOps?: PlanParameters[2]
  readonly chartEdits?: PlanParameters[3]
  readonly sheetPlan?: PlanParameters[4]
  readonly filterStates?: PlanParameters[5]
  readonly hyperlinkEdits?: PlanParameters[6]
  readonly cfStates?: PlanParameters[7]
  readonly dvStates?: PlanParameters[8]
  readonly sheetProtections?: PlanParameters[9]
  readonly definedNamesState?: PlanParameters[10]
  readonly visualAdditions?: PlanParameters[11]
  readonly pageSetupStates?: PlanParameters[12]
  readonly noteStates?: PlanParameters[13]
  readonly tableAdditions?: PlanParameters[14]
  readonly pivotAdditions?: PlanParameters[15]
  readonly pivotCacheRefreshPaths?: PlanParameters[16]
  readonly pivotRefreshUpdates?: PlanParameters[17]
  readonly visualEdits?: PlanParameters[18]
  readonly sparklineAdditions?: PlanParameters[19]
  readonly formulaValues?: PlanParameters[20]
  readonly themeState?: PlanParameters[21]
  readonly workbookProtectionState?: PlanParameters[22]
  readonly protectedRangeStates?: PlanParameters[23]
  readonly bulkConstantFills?: PlanParameters[24]
  readonly tabColorStates?: PlanParameters[25]
  readonly tableEdits?: PlanParameters[26]
  readonly cellImageAdditions?: PlanParameters[27]
  readonly externalLinkOps?: PlanParameters[28]
  readonly redactionStates?: PlanParameters[29]
  readonly slicerState?: PlanParameters[30]
}

/** A package as path → text (XML) or bytes (media). */
export type Entries = ReadonlyMap<string, string | Uint8Array>

/** Plans `request` over `source` through `planCellEditsToXlsx`. */
export function planRequest(source: EntrySource, request: SaveRequest = {}): Promise<MutationPlan> {
  return planCellEditsToXlsx(
    source,
    request.edits ?? [],
    request.structuralOps ?? [],
    request.chartEdits ?? [],
    request.sheetPlan,
    request.filterStates ?? [],
    request.hyperlinkEdits ?? [],
    request.cfStates ?? [],
    request.dvStates ?? [],
    request.sheetProtections ?? [],
    request.definedNamesState ?? null,
    request.visualAdditions ?? [],
    request.pageSetupStates ?? [],
    request.noteStates ?? [],
    request.tableAdditions ?? [],
    request.pivotAdditions ?? [],
    request.pivotCacheRefreshPaths ?? [],
    request.pivotRefreshUpdates ?? [],
    request.visualEdits ?? [],
    request.sparklineAdditions ?? [],
    request.formulaValues ?? [],
    request.themeState ?? null,
    request.workbookProtectionState ?? null,
    request.protectedRangeStates ?? [],
    request.bulkConstantFills ?? [],
    request.tabColorStates ?? [],
    request.tableEdits ?? [],
    request.cellImageAdditions ?? [],
    request.externalLinkOps ?? null,
    request.redactionStates ?? null,
    request.slicerState ?? null,
  )
}

const decoder = new TextDecoder()

/** An `EntrySource` over entries held in memory. */
export function memorySource(entries: Entries): EntrySource {
  return {
    paths: async () => [...entries.keys()],
    has: async (path) => entries.has(path),
    readText: async (path) => {
      const entry = entries.get(path)
      if (entry === undefined) throw new Error(`missing entry ${path}`)
      return typeof entry === 'string' ? entry : decoder.decode(entry)
    },
  }
}

/** What a save wrote: the plan, and the package after it. */
export class SavedBook {
  readonly entries: ReadonlyMap<string, string | Uint8Array>

  constructor(
    readonly plan: MutationPlan,
    before: Entries,
  ) {
    const after = new Map(before)
    for (const path of plan.removedEntries) after.delete(path)
    for (const [path, text] of plan.replaced) after.set(path, text)
    for (const [path, text] of plan.added) after.set(path, text)
    for (const [path, bytes] of plan.addedBinary) after.set(path, bytes)
    this.entries = after
  }

  /** The text of `path` after the save; throws when the package lacks it. */
  text(path: string): string {
    const entry = this.entries.get(path)
    if (entry === undefined) throw new Error(`the saved package has no ${path}`)
    return typeof entry === 'string' ? entry : decoder.decode(entry)
  }

  /** The text of `path` after the save, or undefined. */
  maybeText(path: string): string | undefined {
    return this.entries.has(path) ? this.text(path) : undefined
  }

  has(path: string): boolean {
    return this.entries.has(path)
  }

  /** The worksheet `book` wrote for the sheet at `index` (zero-based). */
  sheet(index = 0): string {
    return this.text(sheetPath(index))
  }

  workbook(): string {
    return this.text('xl/workbook.xml')
  }

  styles(): string {
    return this.text('xl/styles.xml')
  }
}

/** Plans `request` over `entries` and reads back what the save wrote. */
export async function save(entries: Entries, request: SaveRequest = {}): Promise<SavedBook> {
  return new SavedBook(await planRequest(memorySource(entries), request), entries)
}

/** Plans over the package in a .xlsx buffer. */
export async function saveBuffer(
  buffer: Uint8Array,
  request: SaveRequest = {},
): Promise<SavedBook> {
  return save(await entriesOf(buffer), request)
}

/** The entries of a .xlsx buffer: XML and .rels as text, everything else as bytes. */
export async function entriesOf(buffer: Uint8Array): Promise<Map<string, string | Uint8Array>> {
  const zip = await JSZip.loadAsync(buffer)
  const entries = new Map<string, string | Uint8Array>()
  for (const [path, file] of Object.entries(zip.files)) {
    if (file.dir) continue
    entries.set(
      path,
      /\.(xml|rels|vml)$/i.test(path) ? await file.async('string') : await file.async('uint8array'),
    )
  }
  return entries
}

/** A .xlsx buffer holding `entries`. */
export async function bufferOf(entries: Entries): Promise<Buffer> {
  const zip = new JSZip()
  for (const [path, entry] of entries) zip.file(path, entry)
  return zip.generateAsync({ type: 'nodebuffer' })
}

export const SPREADSHEET_NS = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
export const RELATIONSHIPS_NS =
  'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const PACKAGE_RELS_NS = 'http://schemas.openxmlformats.org/package/2006/relationships'
const OFFICE_DOC_REL = `${RELATIONSHIPS_NS}/officeDocument`
const WORKSHEET_REL = `${RELATIONSHIPS_NS}/worksheet`
const STYLES_REL = `${RELATIONSHIPS_NS}/styles`
const WORKSHEET_TYPE = 'application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml'
const STYLES_TYPE = 'application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml'

/** Where `book` puts the sheet at `index` (zero-based). */
export function sheetPath(index: number): string {
  return `xl/worksheets/sheet${index + 1}.xml`
}

export interface BookSheet {
  readonly name: string
  /** the worksheet part; a bare `<sheetData>` worksheet when absent */
  readonly xml?: string
  /** the sheet's relationships part, when it has one */
  readonly rels?: string
  /** extra attributes on the workbook's `<sheet>` element, e.g. ` state="hidden"` */
  readonly attributes?: string
}

export interface BookSpec {
  /** the sheets in tab order; a lone worksheet string is one sheet named `Sheet1` */
  readonly sheets?: readonly BookSheet[] | string
  /** xl/styles.xml; left out when absent */
  readonly styles?: string
  /** what follows `<sheets>` in the workbook (`<definedNames>`, `<calcPr>`, …) */
  readonly workbookTail?: string
  /** what precedes `<sheets>` in the workbook (`<workbookPr>`, `<bookViews>`, …) */
  readonly workbookHead?: string
  /** extra workbook relationships (whole `<Relationship …/>` elements) */
  readonly workbookRels?: string
  /** extra content-type elements (`<Override …/>`, `<Default …/>`) */
  readonly contentTypes?: string
  /** any other parts, by path */
  readonly parts?: Readonly<Record<string, string | Uint8Array>>
}

/** A worksheet holding `sheetData` (and whatever follows it). */
export function worksheet(body = '<sheetData/>', rootAttributes = ''): string {
  return `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<worksheet xmlns="${SPREADSHEET_NS}" xmlns:r="${RELATIONSHIPS_NS}"${rootAttributes}>${body}</worksheet>`
}

/** A small package: a workbook, its sheets, an optional stylesheet and extra parts. */
export function book(spec: BookSpec = {}): Map<string, string | Uint8Array> {
  const sheets: readonly BookSheet[] =
    spec.sheets === undefined
      ? [{ name: 'Sheet1' }]
      : typeof spec.sheets === 'string'
        ? [{ name: 'Sheet1', xml: spec.sheets }]
        : spec.sheets
  const escape = (text: string): string =>
    text.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;')
  const entries = new Map<string, string | Uint8Array>()
  const sheetElements = sheets
    .map(
      (sheet, index) =>
        `<sheet name="${escape(sheet.name)}" sheetId="${index + 1}"${sheet.attributes ?? ''} r:id="rId${index + 1}"/>`,
    )
    .join('')
  entries.set(
    'xl/workbook.xml',
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<workbook xmlns="${SPREADSHEET_NS}" xmlns:r="${RELATIONSHIPS_NS}">${spec.workbookHead ?? ''}<sheets>${sheetElements}</sheets>${spec.workbookTail ?? ''}</workbook>`,
  )
  const rels = sheets.map(
    (_, index) =>
      `<Relationship Id="rId${index + 1}" Type="${WORKSHEET_REL}" Target="worksheets/sheet${index + 1}.xml"/>`,
  )
  if (spec.styles !== undefined) {
    rels.push(
      `<Relationship Id="rId${sheets.length + 1}" Type="${STYLES_REL}" Target="styles.xml"/>`,
    )
  }
  entries.set(
    'xl/_rels/workbook.xml.rels',
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Relationships xmlns="${PACKAGE_RELS_NS}">${rels.join('')}${spec.workbookRels ?? ''}</Relationships>`,
  )
  entries.set(
    '_rels/.rels',
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Relationships xmlns="${PACKAGE_RELS_NS}"><Relationship Id="rId1" Type="${OFFICE_DOC_REL}" Target="xl/workbook.xml"/></Relationships>`,
  )
  const overrides = sheets
    .map(
      (_, index) => `<Override PartName="/${sheetPath(index)}" ContentType="${WORKSHEET_TYPE}"/>`,
    )
    .join('')
  entries.set(
    '[Content_Types].xml',
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>${overrides}${spec.styles === undefined ? '' : `<Override PartName="/xl/styles.xml" ContentType="${STYLES_TYPE}"/>`}${spec.contentTypes ?? ''}</Types>`,
  )
  sheets.forEach((sheet, index) => {
    entries.set(sheetPath(index), sheet.xml ?? worksheet())
    if (sheet.rels !== undefined) {
      entries.set(`xl/worksheets/_rels/sheet${index + 1}.xml.rels`, sheet.rels)
    }
  })
  if (spec.styles !== undefined) entries.set('xl/styles.xml', spec.styles)
  for (const [path, entry] of Object.entries(spec.parts ?? {})) entries.set(path, entry)
  return entries
}

/** A relationships part holding `relationships` (whole `<Relationship …/>` elements). */
export function relsPart(relationships: string): string {
  return `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Relationships xmlns="${PACKAGE_RELS_NS}">${relationships}</Relationships>`
}
