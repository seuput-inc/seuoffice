/// Entries of a styles.xml list section (fonts, fills, borders, cellXfs,
/// dxfs, numFmts) as a markup-compatibility-aware consumer counts them.
///
/// Hancom Cell wraps individual entries in mc:AlternateContent (ECMA-376
/// Part 3) and binds its extension prefix on mc:Choice only:
///   <dxfs count="12"><mc:AlternateContent xmlns:mc="…">
///     <mc:Choice xmlns:hs="…" Requires="hs"><dxf hs:applyExtension="1">…</dxf></mc:Choice>
///     <mc:Fallback><dxf>…</dxf></mc:Fallback></mc:AlternateContent>…
/// Such a block is one entry. Pulling both branches out as two entries
/// shifted every later id and left hs: unbound once the section was
/// rewritten. The resolution rule matches the sidecar's mc_children
/// (visuals.rs): mc:Fallback, else the first mc:Choice.

interface ChildElement {
  /// qualified name as written
  readonly name: string
  /// the element's full markup
  readonly xml: string
  /// markup between the start and end tags; '' for a self-closing element
  readonly inner: string
}

/// Tags, comments, CDATA and processing instructions; the quote alternation
/// keeps '>' inside attribute values from ending a tag early.
const MARKUP =
  /<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<\?[\s\S]*?\?>|<(\/?)([^\s/>!?]+)(?:[^>"']|"[^"]*"|'[^']*')*?(\/?)>/g

/// Top-level child elements of an element's inner markup, matched by depth so
/// nested blocks (an AlternateContent inside a Choice) stay whole.
function childElements(inner: string): ChildElement[] {
  const children: ChildElement[] = []
  let depth = 0
  let open: { name: string; start: number; innerStart: number } | null = null
  for (const match of inner.matchAll(MARKUP)) {
    const [markup, closing, name, selfClosing] = match
    if (name === undefined) continue
    const at = match.index
    if (closing) {
      depth -= 1
      if (depth === 0 && open !== null) {
        children.push({
          name: open.name,
          xml: inner.slice(open.start, at + markup.length),
          inner: inner.slice(open.innerStart, at),
        })
        open = null
      }
      if (depth < 0) return children
      continue
    }
    if (selfClosing) {
      if (depth === 0) children.push({ name, xml: markup, inner: '' })
      continue
    }
    if (depth === 0) open = { name, start: at, innerStart: at + markup.length }
    depth += 1
  }
  return children
}

function localName(name: string): string {
  return name.slice(name.indexOf(':') + 1)
}

function isAlternateContent(name: string): boolean {
  return localName(name) === 'AlternateContent'
}

/// The branch a core-only consumer reads: mc:Fallback, else the first
/// mc:Choice; null when the block offers neither.
function chosenBranch(alternateContentInner: string): ChildElement | null {
  const branches = childElements(alternateContentInner)
  return (
    branches.find((branch) => localName(branch.name) === 'Fallback') ??
    branches.find((branch) => localName(branch.name) === 'Choice') ??
    null
  )
}

/// The `<tag>` elements a core-only consumer reads from a section, in index
/// order — what the sidecar reports and what ids in the workbook point at.
export function resolvedStyleEntries(sectionInner: string, tag: string): string[] {
  return childElements(sectionInner).flatMap((child) => {
    if (child.name === tag) return [child.xml]
    if (!isAlternateContent(child.name)) return []
    const branch = chosenBranch(child.inner)
    return branch === null ? [] : resolvedStyleEntries(branch.inner, tag)
  })
}
