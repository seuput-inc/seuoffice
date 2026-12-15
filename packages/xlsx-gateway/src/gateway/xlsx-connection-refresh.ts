/// Where a fetched query table lands, and how it becomes the values the grid
/// takes.
///
/// A workbook's web query fills a range on a sheet. Finding the query and its
/// destination is the listing side's job: this module builds on
/// `listWorkbookQueries` (genoffice#2345), which walks both shapes Excel
/// writes — a ListObject-backed query (the range lives in
/// `xl/tables/tableN.xml`) and a legacy range query (the range lives in a
/// sheet-scoped `ExternalData_N` defined name). This side answers the two
/// questions a refresh needs: "which URL does this connection read?" and
/// "given the fetched table and the destination range, what goes in each
/// cell?".
///
/// It deliberately does not touch the package: the caller writes the values
/// through the app's normal grid edits, and the save path stores them.

import { callGateway } from './gateway-wasm'
import { readQueries, type PartReader } from './xlsx-connections'

export type { PartReader }

/// A connection the Data menu can refresh, with the range its rows fill.
export interface RefreshableQuery {
  readonly id: string
  readonly name: string
  /// Always a web query for now: a text query reads a local path, which the
  /// SSRF gate rejects, so text connections are left out of the listing.
  readonly kind: 'web'
  /// The URL the connection reads.
  readonly source: string
  readonly sheetName: string
  /// A1 range of the loaded rows, header included.
  readonly range: string
  /// Rows at the top of the range that are the query's header (0 or 1).
  readonly headerRows: number
  /// Trailing rows of the range that hold a ListObject's totals row; a
  /// refresh leaves them alone.
  readonly totalsRows: number
  /// True when the rows live in a ListObject: Excel requires each of its
  /// header cells to equal `tableColumn/@name`, so a refresh preserves them
  /// instead of writing the fetched page's header row over them.
  readonly hasTable: boolean
}

export interface RefreshTarget {
  readonly sheetName: string
  /// 0-based, as the cell-edit API uses.
  readonly startRow: number
  /// 0-based, as the cell-edit API uses.
  readonly startColumn: number
  readonly width: number
  readonly height: number
}

export interface RefreshedTable {
  readonly headers: readonly string[]
  readonly rows: readonly (readonly string[])[]
}

/// One cell of a refresh plan: a typed value to write, or null to clear.
export type RefreshCell = string | number | null

/// The destination's stored shape, as the listing reports it.
export interface TableRefreshShape {
  /// Rows at the top of the destination range that are its header (0 or 1).
  readonly headerRows: number
  /// Trailing rows of a ListObject's totals row, left untouched.
  readonly totalsRows: number
  /// True when the range is a ListObject: its header cells must keep matching
  /// `tableColumn/@name`, so a refresh leaves them exactly as they are.
  readonly hasTable: boolean
}

export interface TableRefreshPlan {
  /// First row of the writable region, in grid coordinates (0-based). The
  /// range's header and totals rows are outside it, so they keep their cells.
  readonly startRow: number
  /// Row-major over the writable region; null cells clear what was there.
  readonly values: readonly (readonly RefreshCell[])[]
  /// Rows the fetched table had beyond the writable region (the range is not
  /// grown yet, so they are dropped and reported to the user).
  readonly droppedRows: number
  /// Columns the fetched table had beyond the destination range.
  readonly droppedColumns: number
}

export async function refreshableQueriesOf(read: PartReader): Promise<RefreshableQuery[]> {
  return readQueries(read, true)
}

export async function connectionSourceOf(
  read: PartReader,
  connectionId: string,
): Promise<string | null> {
  return callGateway('connections.source', [await read('xl/connections.xml'), connectionId])
}

export function a1RangeToTarget(range: string, sheetName: string): RefreshTarget | null {
  return callGateway('connections.target', [range, sheetName])
}

export function planTableRefresh(
  target: RefreshTarget,
  table: RefreshedTable,
  shape: TableRefreshShape,
): TableRefreshPlan {
  return callGateway('connections.plan', [target, table, shape])
}
