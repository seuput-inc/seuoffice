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

import { relsPathFor } from './xlsx-drawing-add'
import { callGateway } from './gateway-wasm'

export class SlicerAddError extends Error {}

export const SLICER_REL_TYPE = 'http://schemas.microsoft.com/office/2007/relationships/slicer'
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
  readonly selectedItems: readonly number[] | null
}

/// Reads every slicer control the package carries, with enough identity (part
/// paths, names) for the session to update-in-place on save. Timeline parts
/// are not read: the session has no timeline persistence yet, and an unread
/// foreign part rides a save untouched.
export async function parseSlicerState(reader: SlicerPartReader): Promise<SlicerPartState[]> {
  const paths = await reader.paths()
  const known = new Set(paths)
  const slicerParts = paths.filter((path) => /^xl\/slicers\/[^/]+\.xml$/.test(path)).sort()
  if (slicerParts.length === 0) return []

  const workbookXml = await reader.readText('xl/workbook.xml')
  const workbookRelsXml = known.has('xl/_rels/workbook.xml.rels')
    ? await reader.readText('xl/_rels/workbook.xml.rels')
    : null
  const { sheets, definitions } = callGateway<{
    sheets: Record<string, string>
    definitions: Record<string, string>
  }>('slicerBindings', [workbookXml, workbookRelsXml ?? ''])
  // tabular@pivotCacheId refers to the pivot cache definition's x14
  // pivotCacheId, an id space of its own — Excel pairs workbook cacheId="110"
  // with x14 pivotCacheId="2124480673". Resolve through the definitions'
  // x14 exts; the workbook cacheId map is only for packages whose definitions
  // carry no ext at all (older files here wrote the cacheId in both places).
  const cachePathByX14Id = new Map<number, string>()
  const cachePathByLegacyCacheId = new Map<number, string>()
  for (const [index, definitionPath] of Object.entries(definitions)) {
    const cacheId = Number(index)
    if (!known.has(definitionPath)) continue
    const x14CacheId = callGateway<number | null>('slicerDefinition', [
      await reader.readText(definitionPath),
    ])
    if (x14CacheId === null) {
      cachePathByLegacyCacheId.set(cacheId, definitionPath)
    } else if (!cachePathByX14Id.has(x14CacheId)) {
      cachePathByX14Id.set(x14CacheId, definitionPath)
    }
  }

  // Cache parts by @name.
  const cachesByName = new Map<string, ParsedCachePart>()
  for (const path of paths) {
    if (!/^xl\/slicerCaches\/[^/]+\.xml$/.test(path)) continue
    const parsed = callGateway<ParsedCachePart | null>('slicerCache', [
      path,
      await reader.readText(path),
    ])
    if (parsed) cachesByName.set(parsed.name, parsed)
  }

  // Worksheet rels: which sheet hosts which control part.
  const hostByPart = new Map<string, string>()
  for (const path of paths) {
    if (!/^xl\/worksheets\/[^/]+\.xml$/.test(path)) continue
    const relsPath = relsPathFor(path)
    if (!known.has(relsPath)) continue
    for (const part of callGateway<string[]>('slicerHosts', [
      path,
      await reader.readText(relsPath),
    ]))
      hostByPart.set(part, path)
  }
  const states: SlicerPartState[] = []
  for (const partPath of slicerParts) {
    const xml = await reader.readText(partPath)
    for (const control of callGateway<Pick<SlicerPartState, 'name' | 'cacheName' | 'caption'>[]>(
      'slicerControls',
      [xml],
    )) {
      const cache = cachesByName.get(control.cacheName)
      const host = hostByPart.get(partPath)
      if (cache === undefined || host === undefined) continue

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
        sheetId: sheets[host] ?? '',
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
