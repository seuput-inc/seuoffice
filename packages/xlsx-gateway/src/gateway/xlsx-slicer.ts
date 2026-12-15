/// Slicer OOXML persistence (MS-XLSX x14 slicers). Timelines (x15) are not
/// persisted by this writer: their parts ride a save untouched, and the
/// session timeline feature stays session-only (to land separately).
///
/// Write side: session slicer panels are materialized as
///   xl/slicerCaches/slicerCacheN.xml   (pivot binding + member selection)
///   xl/slicers/slicerN.xml             (the controls: name/caption/geometry;
///     one part per worksheet, several controls can share it)
/// wired up by
///   worksheet rels (…/2007/relationships/slicer) + worksheet extLst
///     x14:slicerList ext entries,
///   workbook rels (…/slicerCache) + workbook extLst x14:slicerCaches ext
///     entries,
///   the bound pivotCacheDefinition's own x14 ext (pivotCacheId, its own
///     slicer-space id — not the workbook cacheId) — tabular@pivotCacheId
///     must equal it or Excel drops the whole slicerCache part as
///     'Removed Part: slicerCache',
///   one definedName per slicerCache named exactly like the cache
///     (slicerCacheDefinition@name, "#N/A", no hidden attribute — a different
///     name or hidden="1" makes Excel repair the slicer cache),
///   [Content_Types].xml overrides per part.
///
/// Read side mirrors the writer (the reader keys on container element names
/// and relationship types). The x14 ext URIs below are the MS-XLSX 2.2.2
/// values — Excel writes exactly these, and the planner's ext wiring keys on the
/// worksheet one, so a wrong URI both hides our ext from Excel and makes
/// Excel-authored parts invisible here. A test pins the literal strings: a
/// writer-mirrors-reader round trip cannot catch a wrong constant.
///
/// Pivot binding: slicerCacheDefinition carries tabular@pivotCacheId (the
/// bound pivot cache definition's x14 pivotCacheId — Excel keeps those in an
/// id space separate from workbook pivotCache@cacheId) and a
/// pivotTables/pivotTable entry whose tabId is the hosting worksheet's sheetId
/// and whose name is the pivot table's own name (MS-XLSX) — Excel does not
/// bind the slicer to its pivot without them. The reader resolves the id
/// through each definition's x14 ext and only falls back to workbook cacheId
/// for packages whose definitions carry no ext at all.

import { relsPathFor, resolveRelTarget } from './xlsx-drawing-add'
import { parseRelationships } from './xlsx-sheets'

export class SlicerAddError extends Error {}

export const SLICER_REL_TYPE = 'http://schemas.microsoft.com/office/2007/relationships/slicer'
/// The x14 pivotCacheDefinition ext that makes a pivot cache slicer-bound
/// (MS-XLSX): its @pivotCacheId is what tabular@pivotCacheId must equal. The
/// id lives in its own space, unrelated to the workbook pivotCache@cacheId.
const PIVOT_CACHE_SLICER_EXT_URI = '{725AE2AE-9491-48be-B2B4-4EB974FC3084}'

function decodeAttribute(value: string): string {
  return value
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&amp;/g, '&')
}

/// Same tolerance as xlsx-sheets readAttribute: double-quoted attributes.
function attr(element: string, name: string): string | undefined {
  return new RegExp(`(?:^|\\s)${name}="([^"]*)"`).exec(element)?.[1]
}

// ─── Write-side model ──────────────────────────────────────────────────────

/// One selectable member: `x` is the sharedItems index of the member in the
/// bound pivot cache field (what slicerCache items/@x stores).
export interface SlicerItemWrite {
  readonly x: number
  readonly selected: boolean
}

export interface SlicerControlWrite {
  /// Worksheet part that hosts the control (its rels + extLst get wired).
  readonly worksheetPath: string
  /// Bound pivotTable part path; supplies cacheId + tabId.
  readonly pivotPath: string
  /// slicerCacheDefinition/@sourceName — the bound cache field's name.
  readonly sourceName: string
  /// Control caption shown in the header.
  readonly caption: string
  /// slicer@name — stable file identity from a previous save (restore).
  readonly name?: string | undefined
  /// Existing part paths from a previous save; present = update in place.
  readonly partPath?: string | undefined
  readonly cachePath?: string | undefined
  /// slicerCacheDefinition/@name from a previous save.
  readonly cacheName?: string | undefined
  /// Every member of the field with its selection state.
  readonly items: readonly SlicerItemWrite[]
}

export interface SlicerRemovalWrite {
  readonly partPath: string
  readonly cachePath: string
}

/// The slicer-space id a pivotCacheDefinition's x14 ext carries, or null when
/// the definition has no slicer ext. This is NOT the workbook
/// pivotCache@cacheId: Excel keeps the two in separate id spaces (a genuine
/// file pairs cacheId="110" with x14 pivotCacheId="2124480673"), and only this
/// id is what slicerCache tabular@pivotCacheId refers to.
function x14PivotCacheIdOf(definitionXml: string): number | null {
  const ext = new RegExp(
    `<ext\\b[^>]*\\buri="${PIVOT_CACHE_SLICER_EXT_URI}"[^>]*>[\\s\\S]*?</ext>`,
  ).exec(definitionXml)?.[0]
  if (ext === undefined) return null
  const raw = attr(/<x14:pivotCacheDefinition\b[^>]*>/.exec(ext)?.[0] ?? '', 'pivotCacheId')
  const parsed = raw === undefined ? Number.NaN : Number(raw)
  return Number.isInteger(parsed) && parsed > 0 ? parsed : null
}

interface RawAttribute {
  readonly name: string
  /// The attribute exactly as written (escaped), ready to concatenate.
  readonly raw: string
}

/// Attributes of a start-tag string with their original entity escaping, so
/// Excel-authored attributes survive a part rewrite verbatim.
function rawAttributes(startTag: string): RawAttribute[] {
  const attributes: RawAttribute[] = []
  for (const match of startTag.matchAll(/([A-Za-z_][\w.:-]*)\s*=\s*("[^"]*"|'[^']*')/g)) {
    attributes.push({ name: match[1]!, raw: `${match[1]}=${match[2]}` })
  }
  return attributes
}

/// One control inside a slicers part. Excel keeps every slicer of a worksheet
/// in one xl/slicers/slicerN.xml part, so a rewrite of one control must carry
/// the others through; the identity attributes (name/cache/caption) belong to
/// the session, every other attribute and the child content stay verbatim.
interface CarriedSlicerControl {
  readonly name: string
  readonly cacheName: string
  readonly caption: string
  readonly attributes: string
  readonly inner: string
  /// The session owns this control: a missing rowHeight gets Excel's default.
  /// Preserved controls keep exactly the attributes the file carried.
  readonly requireRowHeight?: boolean
}

/// Every <slicer> in a part, self-closing or with children (an Excel slicer
/// with an extLst is the paired form). Names/cache/caption are decoded;
/// attributes keep the raw start-tag escapes of everything else.
function parseSlicerControls(xml: string): CarriedSlicerControl[] {
  const controls: CarriedSlicerControl[] = []
  const tag = /<slicer\b[^>]*?(\/?)>/g
  let match: RegExpExecArray | null
  while ((match = tag.exec(xml)) !== null) {
    const start = match[0]
    const startAt = match.index
    let inner = ''
    if (match[1] !== '/') {
      const close = xml.indexOf('</slicer>', startAt + start.length)
      if (close === -1) break
      inner = xml.slice(startAt + start.length, close)
      tag.lastIndex = close + '</slicer>'.length
    }
    const name = attr(start, 'name')
    const cache = attr(start, 'cache')
    if (name === undefined || cache === undefined) continue
    let attributes = ''
    for (const attribute of rawAttributes(start)) {
      if (attribute.name === 'name' || attribute.name === 'cache' || attribute.name === 'caption') {
        continue
      }
      attributes += ' ' + attribute.raw
    }
    controls.push({
      name: decodeAttribute(name),
      cacheName: decodeAttribute(cache),
      caption: decodeAttribute(attr(start, 'caption') ?? name),
      attributes,
      inner,
    })
  }
  return controls
}

// ─── Read side ─────────────────────────────────────────────────────────────

export interface SlicerPartState {
  /// Sidecar sheet id (`sheet-<workbook sheetId attribute>`).
  readonly sheetId: string
  readonly worksheetPath: string
  readonly partPath: string
  readonly cachePath: string
  /// slicer@name.
  readonly name: string
  /// slicerCacheDefinition@name.
  readonly cacheName: string
  /// slicerCacheDefinition@sourceName (the bound cache field's name).
  readonly sourceName: string
  readonly caption: string
  /// pivotCacheDefinition part path resolved from the cache binding; null
  /// when unresolvable.
  readonly pivotCacheDefinitionPath: string | null
  /// sharedItems indices of the selected members; null = the cache carried
  /// no item list (treat as unfiltered).
  readonly selectedItems: readonly number[] | null
}

export interface SlicerPartReader {
  paths(): Promise<readonly string[]>
  readText(path: string): Promise<string>
}

interface ParsedCachePart {
  readonly path: string
  readonly name: string
  readonly sourceName: string
  /// tabular@pivotCacheId — the bound pivot cache definition's x14 slicer id
  /// (its own id space, not the workbook cacheId); null when the part
  /// carries none.
  readonly pivotCacheId: number | null
  /// true when the data section is tabular (OLAP caches cannot be
  /// represented by the session model).
  readonly tabular: boolean
  readonly selectedItems: readonly number[] | null
}

function parseCachePart(path: string, xml: string): ParsedCachePart | null {
  const root = 'slicerCacheDefinition'
  const element = new RegExp(`<${root}(?:\\s[^>]*)?(?:/>|[\\s\\S]*?</${root}>)`).exec(xml)?.[0]
  if (element === undefined) return null
  const name = attr(element, 'name')
  const sourceName = attr(element, 'sourceName')
  if (name === undefined || sourceName === undefined) return null

  const tabular = /<tabular\b/.test(element)
  const pivotCacheIdRaw =
    attr(/<tabular\b[^>]*>/.exec(element)?.[0] ?? '', 'pivotCacheId') ??
    attr(element, 'pivotCacheId')
  const pivotCacheId = pivotCacheIdRaw === undefined ? null : Number(pivotCacheIdRaw)

  let selectedItems: readonly number[] | null = null
  const itemsBlock = /<items\b[^>]*>([\s\S]*?)<\/items>/.exec(element)?.[1]
  if (itemsBlock !== undefined) {
    const selected: number[] = []
    for (const item of itemsBlock.matchAll(/<i\b[^>]*\/>/g)) {
      const x = attr(item[0], 'x')
      if (x === undefined) continue
      const index = Number(x)
      if (!Number.isInteger(index) || index < 0) continue
      if (attr(item[0], 's') === '1') selected.push(index)
    }
    selectedItems = selected
  }

  return {
    path,
    name: decodeAttribute(name),
    sourceName: decodeAttribute(sourceName),
    pivotCacheId: pivotCacheId !== null && Number.isInteger(pivotCacheId) ? pivotCacheId : null,
    tabular,
    selectedItems,
  }
}

/// Reads every slicer control the package carries, with enough identity (part
/// paths, names) for the session to update-in-place on save. Timeline parts
/// are not read: the session has no timeline persistence yet, and an unread
/// foreign part rides a save untouched.
export async function parseSlicerState(reader: SlicerPartReader): Promise<SlicerPartState[]> {
  const paths = await reader.paths()
  const slicerParts = paths.filter((path) => /^xl\/slicers\/[^/]+\.xml$/.test(path)).sort()
  if (slicerParts.length === 0) return []

  const workbookXml = await reader.readText('xl/workbook.xml')
  const workbookRelsXml = (await hasEntry(reader, 'xl/_rels/workbook.xml.rels'))
    ? await reader.readText('xl/_rels/workbook.xml.rels')
    : null
  const workbookRels = workbookRelsXml === null ? [] : parseRelationships(workbookRelsXml)
  const relTarget = (relId: string): string | null => {
    const entry = workbookRels.find((rel) => rel.id === relId)
    if (!entry) return null
    return resolveRelTarget('xl/workbook.xml', entry.target)
  }

  // Workbook pivotCaches: cacheId → pivotCacheDefinition part path.
  const cachePathByCacheId = new Map<number, string>()
  for (const pivotCache of workbookXml.matchAll(/<pivotCache\b[^>]*>/g)) {
    const cacheId = attr(pivotCache[0], 'cacheId')
    const relId = attr(pivotCache[0], 'r:id')
    if (cacheId === undefined || relId === undefined) continue
    const parsed = Number(cacheId)
    const target = relTarget(relId)
    if (target === null || !Number.isInteger(parsed)) continue
    cachePathByCacheId.set(parsed, target)
  }
  // tabular@pivotCacheId refers to the pivot cache definition's x14
  // pivotCacheId, an id space of its own — Excel pairs workbook cacheId="110"
  // with x14 pivotCacheId="2124480673". Resolve through the definitions'
  // x14 exts; the workbook cacheId map is only for packages whose definitions
  // carry no ext at all (older files here wrote the cacheId in both places).
  const cachePathByX14Id = new Map<number, string>()
  const cachePathByLegacyCacheId = new Map<number, string>()
  for (const [cacheId, definitionPath] of cachePathByCacheId) {
    if (!(await hasEntry(reader, definitionPath))) continue
    const x14CacheId = x14PivotCacheIdOf(await reader.readText(definitionPath))
    if (x14CacheId === null) {
      cachePathByLegacyCacheId.set(cacheId, definitionPath)
    } else if (!cachePathByX14Id.has(x14CacheId)) {
      cachePathByX14Id.set(x14CacheId, definitionPath)
    }
  }

  // Worksheet part path → sidecar sheet id (sheet-<sheetId attr>).
  const sheetIdByWorksheet = new Map<string, string>()
  for (const sheet of workbookXml.matchAll(/<sheet\b[^>]*>/g)) {
    const sheetId = attr(sheet[0], 'sheetId')
    const relId = attr(sheet[0], 'r:id')
    if (sheetId === undefined || relId === undefined) continue
    const target = relTarget(relId)
    if (target !== null) sheetIdByWorksheet.set(target, `sheet-${decodeAttribute(sheetId)}`)
  }

  // Cache parts by @name.
  const cachesByName = new Map<string, ParsedCachePart>()
  for (const path of paths) {
    if (!/^xl\/slicerCaches\/[^/]+\.xml$/.test(path)) continue
    const parsed = parseCachePart(path, await reader.readText(path))
    if (parsed) cachesByName.set(parsed.name, parsed)
  }

  // Worksheet rels: which sheet hosts which control part.
  const hostByPart = new Map<string, string>()
  for (const path of paths) {
    if (!/^xl\/worksheets\/[^/]+\.xml$/.test(path)) continue
    const relsPath = relsPathFor(path)
    if (!(await hasEntry(reader, relsPath))) continue
    for (const entry of parseRelationships(await reader.readText(relsPath))) {
      if (entry.type !== SLICER_REL_TYPE) continue
      hostByPart.set(resolveRelTarget(path, entry.target), path)
    }
  }

  const states: SlicerPartState[] = []
  for (const partPath of slicerParts) {
    const xml = await reader.readText(partPath)
    for (const control of parseSlicerControls(xml)) {
      const cache = cachesByName.get(control.cacheName)
      const host = hostByPart.get(partPath)
      if (cache === undefined || host === undefined) continue
      if (!cache.tabular) continue // OLAP caches: skip
      // Binding: tabular@pivotCacheId is the bound definition's x14 slicer id;
      // only a definition without any x14 ext falls back to the workbook
      // cacheId (tabId is a sheetId, never a cache discriminator).
      let pivotCacheDefinitionPath: string | null = null
      if (cache.pivotCacheId !== null) {
        pivotCacheDefinitionPath =
          cachePathByX14Id.get(cache.pivotCacheId) ??
          cachePathByLegacyCacheId.get(cache.pivotCacheId) ??
          null
      }
      states.push({
        sheetId: sheetIdByWorksheet.get(host) ?? '',
        worksheetPath: host,
        partPath,
        cachePath: cache.path,
        name: control.name,
        cacheName: cache.name,
        sourceName: cache.sourceName,
        caption: control.caption,
        pivotCacheDefinitionPath,
        selectedItems: cache.selectedItems,
      })
    }
  }
  return states
}

async function hasEntry(reader: SlicerPartReader, path: string): Promise<boolean> {
  return (await reader.paths()).includes(path)
}
