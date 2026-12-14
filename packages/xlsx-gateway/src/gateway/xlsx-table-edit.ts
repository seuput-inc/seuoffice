import { type TableArea, type TableStyleOptions } from './xlsx-table-add'

/// Table Design changes to tables already in the file: the table part is
/// rewritten in place (name, ref, columns, header/totals bands, style info)
/// or unregistered for Convert to Range. Fail-closed like table additions.

export class TableEditError extends Error {}

export interface TableEdit extends TableStyleOptions {
  readonly worksheetPath: string
  /// displayName (or name) of the table part at open time.
  readonly tableName: string
  readonly name?: string | undefined
  readonly area?: TableArea | undefined
  readonly columnNames?: readonly string[] | undefined
  readonly style?: string | undefined
  readonly bandedRows?: boolean | undefined
  readonly remove?: true | undefined
}
