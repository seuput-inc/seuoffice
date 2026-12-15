import { decodeXmlEntities, rootNamespaceElements } from './xlsx-xml-scan'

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

const INVALID_NAME_CHARACTERS = /[\\/?*[\]:]/

export function validateSheetName(name: string): void {
  if (name.length === 0 || name.length > 31) {
    throw new SheetEditError(`Sheet name "${name}" must be 1-31 characters long.`)
  }
  if (INVALID_NAME_CHARACTERS.test(name)) {
    throw new SheetEditError(
      `Sheet name "${name}" contains a forbidden character (\\ / ? * [ ] :).`,
    )
  }
  if (name.startsWith("'") || name.endsWith("'")) {
    throw new SheetEditError(`Sheet name "${name}" cannot start or end with an apostrophe.`)
  }
}

export interface SheetElement {
  readonly xml: string
  readonly name: string
  readonly hidden: boolean
  readonly veryHidden: boolean
  readonly relationshipId: string | undefined
}

export function parseSheetElements(workbookXml: string): SheetElement[] {
  const elements: SheetElement[] = []
  for (const element of rootNamespaceElements(workbookXml, 'sheet')) {
    const name = element.attributes.get('name')
    if (name === undefined) continue
    const state = element.attributes.get('state')
    elements.push({
      xml: workbookXml.slice(element.start, element.end),
      name,
      hidden: state === 'hidden' || state === 'veryHidden',
      veryHidden: state === 'veryHidden',
      // The relationships namespace is conventionally bound to "r", but any
      // prefix is legal — fall back to whatever prefix the producer chose.
      relationshipId:
        element.attributes.get('r:id') ??
        [...element.attributes].find(([attribute]) => /^[A-Za-z_][\w.-]*:id$/.test(attribute))?.[1],
    })
  }
  return elements
}

/// Relationship ids are read quote-agnostically, for the same reason as
/// pptx-engine's maxRelationshipIdNumber: a .rels part that spells its ids
/// with single quotes still holds them, so no id may be handed out twice.
const RELATIONSHIP_ID = /\bId\s*=\s*(["'])rId(\d+)\1/g

function relationshipIds(relationshipsXml: string): Set<string> {
  return new Set([...relationshipsXml.matchAll(RELATIONSHIP_ID)].map((match) => `rId${match[2]}`))
}

function firstFreeRelationshipId(used: ReadonlySet<string>): string {
  let index = 1
  while (used.has(`rId${index}`)) index += 1
  return `rId${index}`
}

export function nextFreeRelationshipId(relationshipsXml: string): string {
  return firstFreeRelationshipId(relationshipIds(relationshipsXml))
}

/// Removes the [Content_Types].xml Override for any part path (worksheets,
/// drawings, charts, comments, tables). Parts covered by a Default extension
/// mapping have no Override; the call is a no-op for them.
export function removePartOverride(contentTypesXml: string, partPath: string): string {
  return contentTypesXml.replace(
    new RegExp(`<Override\\b[^>]*PartName="/${escapeRegExp(partPath)}"[^>]*/>\\s*`),
    '',
  )
}

export function removeRelationshipById(relationshipsXml: string, relationshipId: string): string {
  return relationshipsXml.replace(
    new RegExp(`<Relationship\\b[^>]*\\bId="${escapeRegExp(relationshipId)}"[^>]*/>\\s*`),
    '',
  )
}

export interface ParsedRelationship {
  readonly id: string | undefined
  readonly type: string
  readonly target: string
  readonly external: boolean
}

export function parseRelationships(relsXml: string): ParsedRelationship[] {
  const entries: ParsedRelationship[] = []
  for (const match of relsXml.matchAll(/<Relationship\b[^>]*?\/>/g)) {
    const element = match[0]
    const type = readAttribute(element, 'Type')
    const target = readAttribute(element, 'Target')
    if (type === undefined || target === undefined) continue
    entries.push({
      id: readAttribute(element, 'Id'),
      type: decodeAttribute(type),
      target: decodeAttribute(target),
      external: readAttribute(element, 'TargetMode') === 'External',
    })
  }
  return entries
}

/// displayName of the table defined in a table part — the token surviving
/// formulas would use in structured references (Table1[Amount]).
export function tableDisplayName(tableXml: string): string | undefined {
  const openTag = /<table\b[^>]*>/.exec(tableXml)?.[0]
  if (!openTag) return undefined
  const name = readAttribute(openTag, 'displayName') ?? readAttribute(openTag, 'name')
  return name === undefined ? undefined : decodeAttribute(name)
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
