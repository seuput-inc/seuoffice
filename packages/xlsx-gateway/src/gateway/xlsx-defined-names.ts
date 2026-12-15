import { prefixOf, rootNamespaceElements } from './xlsx-xml-scan'

export class DefinedNameError extends Error {}

export interface DefinedNameEntry {
  readonly name: string
  readonly formula: string
  /// localSheetId (position in workbook sheet order) for sheet-scoped names.
  readonly sheetIndex?: number | undefined
}

export interface DefinedNamesState {
  readonly names: readonly DefinedNameEntry[]
  readonly preserveNames: readonly string[]
}

/**
 * Append entries to the workbook's `<definedNames>` section, creating the
 * section where there is none.
 *
 * Shared with the redaction mirror (`applyRedactionNameMirror`), which writes
 * into the same section with a different idea of what an entry means. The
 * schema order is the fiddly part — `<definedNames>` follows `<sheets>`, but
 * only after `<functionGroups>` and `<externalReferences>` when those are
 * present — so it is done once here rather than twice.
 */
export function appendDefinedNames(workbookXml: string, additions: string): string {
  const section = rootNamespaceElements(workbookXml, 'definedNames')[0]
  if (section) {
    const prefixed = withPrefix(additions, prefixOf(section.name))
    if (section.closeStart === section.end) {
      // written self-closed: open it to hold the entries, or drop it when there are none
      if (additions === '') return workbookXml
      const name = section.name
      const open = workbookXml.slice(section.start, section.openEnd).replace(/\s*\/>$/, '>')
      return (
        workbookXml.slice(0, section.start) +
        `${open}${prefixed}</${name}>` +
        workbookXml.slice(section.end)
      )
    }
    const inner = workbookXml.slice(section.openEnd, section.closeStart) + prefixed
    if (inner === '') {
      return workbookXml.slice(0, section.start) + workbookXml.slice(section.end)
    }
    return workbookXml.slice(0, section.openEnd) + inner + workbookXml.slice(section.closeStart)
  }
  if (additions === '') return workbookXml
  // Schema order: definedNames follows sheets (and functionGroups/externalReferences).
  const anchor = rootNamespaceElements(workbookXml, 'sheets')[0]
  if (!anchor) throw new DefinedNameError('workbook.xml has no sheets element.')
  const groups = rootNamespaceElements(workbookXml, 'functionGroups')[0]
  const externals = rootNamespaceElements(workbookXml, 'externalReferences')[0]
  let at = externals ? externals.end : anchor.end
  // functionGroups only counts when externalReferences is absent: the later
  // element is the one the section must follow
  if (!externals && groups) at = groups.end
  const prefix = prefixOf(anchor.name)
  const name = prefix === '' ? 'definedNames' : `${prefix}:definedNames`
  return `${workbookXml.slice(0, at)}<${name}>${withPrefix(additions, prefix)}</${name}>${workbookXml.slice(at)}`
}

/// The entries are written for the default namespace; a part that binds the
/// namespace to a prefix needs them in it.
function withPrefix(entries: string, prefix: string): string {
  return prefix === ''
    ? entries
    : entries.replace(/<(\/?)definedName(?=[\s>/])/g, `<$1${prefix}:definedName`)
}

export function escapeXmlText(input: string): string {
  return input.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
}
