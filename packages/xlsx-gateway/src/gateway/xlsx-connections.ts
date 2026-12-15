/// Read-only list of a workbook's data connections and Power Query queries
/// for Data › Queries & Connections (genoffice#2051). Nothing here refreshes
/// or rewrites a query: the parts stay untouched in the package, so Excel can
/// still refresh them, and this only says what the workbook depends on and
/// where each query's rows land.

import { callGateway } from './gateway-wasm'

export type WorkbookQueryKind = 'powerQuery' | 'web' | 'text' | 'database' | 'other'

export interface WorkbookQuery {
  /// The Power Query query name, or the connection name for other kinds.
  readonly name: string
  readonly kind: WorkbookQueryKind
  /// URL (web) or file (text) the connection reads; absent for Power Query
  /// (its sources live inside the query definition) and databases (the
  /// connection string can carry credentials).
  readonly source?: string
  readonly description?: string
  /// Where the query's rows are loaded; absent for a connection-only query.
  readonly destination?: {
    readonly sheet: string
    readonly table?: string
    /// True when the rows live in a ListObject (a table part), not a bare
    /// range: its header cells must keep matching `tableColumn/@name`.
    readonly hasTable: boolean
    /// A1 range of the loaded rows, header included.
    readonly range: string
    /// Rows at the top of the range that are the query's header (0 or 1).
    readonly headerRows: number
    /// Trailing rows of the range that hold a ListObject's totals row (0 or 1).
    /// A refresh leaves them alone.
    readonly totalsRows: number
    /// Data rows (the header and totals rows excluded).
    readonly rows: number
  }
}

/// Reads a package part as text; undefined when the part does not exist.
export type PartReader = (path: string) => Promise<string | undefined>

interface ParsedConnection {
  readonly id: string
  readonly query: Omit<WorkbookQuery, 'destination'>
}

export function parseConnections(connectionsXml: string): ParsedConnection[] {
  return callGateway('connections.parse', [connectionsXml])
}

interface Part {
  readonly part: string
  readonly rels: string
}
interface Sheet extends Part {
  readonly index: number
  readonly sheet: string
}
interface Link extends Part {
  readonly table: boolean
}

/// Follow only the internal paths the engine selected. Keep the I/O async
/// and pass compact query metadata back instead of a copy of every part.
export async function readQueries<T>(read: PartReader, refresh: boolean): Promise<T[]> {
  const connections = await read('xl/connections.xml')
  if (!connections) return []
  const workbook = (await read('xl/workbook.xml')) ?? ''
  const sheets = callGateway<Sheet[]>('connections.sheets', [
    workbook,
    await read('xl/_rels/workbook.xml.rels'),
  ])
  const queries: unknown[] = []
  let remaining = 10000
  async function links(part: Part, table: boolean) {
    return callGateway<Link[]>('connections.links', [part.part, await read(part.rels), table])
  }
  async function add(sheet: Sheet, link: Link, table: unknown) {
    const query = callGateway('connections.query', [await read(link.part)])
    queries.push({ sheet: sheet.sheet, index: sheet.index, table, query })
  }
  walk: for (const sheet of sheets) {
    for (const link of await links(sheet, false)) {
      if (--remaining < 0) throw new Error('Too many query links.')
      if (!link.table) {
        await add(sheet, link, null)
        if (queries.length >= 500) break walk
        continue
      }
      const table = callGateway('connections.host', [await read(link.part)])
      if (!table) continue
      for (const query of await links(link, true)) {
        await add(sheet, query, table)
        if (queries.length >= 500) break walk
      }
    }
  }
  return callGateway('connections.list', [connections, workbook, queries, refresh])
}

export async function listWorkbookQueries(read: PartReader): Promise<WorkbookQuery[]> {
  return readQueries(read, false)
}
