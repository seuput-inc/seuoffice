import { callGateway } from './gateway-wasm'
import { decodeXmlEntities } from './xlsx-xml-scan'

/// Sheet-level workbook surgery: rename, add, and remove worksheets. Renames
/// rewrite every qualified reference (other sheets' formulas, defined names,
/// chart series, hyperlink anchors); removals fail closed when anything still
/// references the sheet. All operations rebuild workbook.xml's sheet list in
/// the caller-provided final tab order.

export class SheetEditError extends Error {}

export interface SheetEditPlan {
  /// original file name → new name, for sheets already in the package
  readonly renames: readonly { readonly sheetName: string; readonly newName: string }[]
  /// final names of new sheets; a sourceSheetName means the part is seeded by
  /// cloning that sheet's part instead of a blank template
  readonly additions: readonly {
    readonly name: string
    readonly sourceSheetName?: string | undefined
  }[]
  /// original file names of sheets to delete
  readonly removals: readonly string[]
  /// the complete final tab order, as final names
  readonly order: readonly string[]
  /// visibility toggles, keyed by original (pre-rename) or added name
  readonly hiddenChanges?: readonly { readonly sheetName: string; readonly hidden: boolean }[]
  /// True when the tab order differs from the file — calcChain sheet indexes
  /// go stale, so the save drops it for Excel to rebuild.
  readonly orderChanged?: boolean
}

export function validateSheetName(name: string): void {
  callGateway('validateSheet', [name], SheetEditError)
}

export interface SheetElement {
  readonly xml: string
  readonly name: string
  readonly hidden: boolean
  readonly veryHidden: boolean
  readonly relationshipId: string | undefined
}

export function workbookSheets(
  xml: string,
): Array<
  Omit<SheetElement, 'relationshipId'> & { relationshipId: string | null; sheetId: string | null }
> {
  return callGateway('sheetList', [xml])
}
export function parseSheetElements(workbookXml: string): SheetElement[] {
  return workbookSheets(workbookXml).map(({ xml, name, hidden, veryHidden, relationshipId }) => ({
    xml,
    name,
    hidden,
    veryHidden,
    relationshipId: relationshipId ?? undefined,
  }))
}

/// Relationship ids are read quote-agnostically, for the same reason as
/// pptx-engine's maxRelationshipIdNumber: a .rels part that spells its ids
/// with single quotes still holds them, so no id may be handed out twice.
export function nextFreeRelationshipId(relationshipsXml: string): string {
  return callGateway('nextRel', [relationshipsXml])
}

/// Removes the [Content_Types].xml Override for any part path (worksheets,
/// drawings, charts, comments, tables). Parts covered by a Default extension
/// mapping have no Override; the call is a no-op for them.
export function removePartOverride(contentTypesXml: string, partPath: string): string {
  return callGateway('removeOverride', [contentTypesXml, partPath])
}

export function removeRelationshipById(relationshipsXml: string, relationshipId: string): string {
  return callGateway('removeRelationship', [relationshipsXml, relationshipId])
}

export interface ParsedRelationship {
  readonly id: string | undefined
  readonly type: string
  readonly target: string
  readonly external: boolean
}

export function parseRelationships(relsXml: string): ParsedRelationship[] {
  return callGateway<(Omit<ParsedRelationship, 'id'> & { id: string | null })[]>('relationships', [
    relsXml,
  ]).map((rel) => ({ ...rel, id: rel.id ?? undefined }))
}

/// displayName of the table defined in a table part — the token surviving
/// formulas would use in structured references (Table1[Amount]).
export function tableDisplayName(tableXml: string): string | undefined {
  return callGateway<string | null>('tableName', [tableXml]) ?? undefined
}

export function readAttribute(elementXml: string, name: string): string | undefined {
  const match = new RegExp(`(?:^|\\s)${escapeRegExp(name)}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`).exec(
    elementXml,
  )
  return match?.[1] ?? match?.[2]
}

export function escapeRegExp(input: string): string {
  return input.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

export const decodeAttribute = decodeXmlEntities
