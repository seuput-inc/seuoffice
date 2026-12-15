/// Worksheet protection: `<sheetProtection>` with Excel's permission flags
/// and password hash. Also: workbook structure protection
/// (`<workbookProtection>`) and allow-edit ranges (`<protectedRanges>`).
import type { SheetPasswordHash } from './xlsx-protection-hash'

export class SheetProtectionError extends Error {}

export const SHEET_PROTECTION_PERMISSIONS = [
  'selectLockedCells',
  'selectUnlockedCells',
  'formatCells',
  'formatColumns',
  'formatRows',
  'insertColumns',
  'insertRows',
  'insertHyperlinks',
  'deleteColumns',
  'deleteRows',
  'sort',
  'autoFilter',
  'pivotTables',
  'objects',
  'scenarios',
] as const

export type SheetProtectionPermission = (typeof SHEET_PROTECTION_PERMISSIONS)[number]
export type SheetProtectionAllow = Record<SheetProtectionPermission, boolean>

/// What Excel's Protect Sheet dialog pre-checks.
export const DEFAULT_SHEET_PROTECTION_ALLOW: SheetProtectionAllow = {
  selectLockedCells: true,
  selectUnlockedCells: true,
  formatCells: false,
  formatColumns: false,
  formatRows: false,
  insertColumns: false,
  insertRows: false,
  insertHyperlinks: false,
  deleteColumns: false,
  deleteRows: false,
  sort: false,
  autoFilter: false,
  pivotTables: false,
  objects: false,
  scenarios: false,
}

export interface SheetProtectionWrite {
  readonly protected: boolean
  /// Absent together with `password`: keep the file's own flags (legacy toggle).
  readonly allow?: SheetProtectionAllow | undefined
  readonly password?: SheetPasswordHash | null | undefined
  /// The caller checked the file's password; unprotecting may drop the hash.
  readonly verified?: boolean | undefined
}

export interface ProtectedRangeState {
  readonly name: string
  readonly sqref: string
  /// Optional per-range password (Excel's own legacy/spi hash), already hashed
  /// by the caller via hashSheetPassword. Files whose existing ranges carry a
  /// password still fail closed below — the read side does not return hashes,
  /// so a rewrite cannot preserve them.
  readonly password?: SheetPasswordHash | null | undefined
}
