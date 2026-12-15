import { describe, expect, it } from 'vitest'

import { dateStyleIndexes } from '../src/gateway/xlsx-gateway'
import { parseStylesheetFormats } from '../src/gateway/xlsx-style-read'
import { resolvedStyleEntries } from '../src/gateway/xlsx-style-entries'
import type { WorkbookStyleEdit } from '../src/shared/edit-schemas'
import { book, save, worksheet, type SaveRequest, type SavedBook } from './helpers/save-harness'

// Shapes Hancom Cell (HCell 11.0) writes into xl/styles.xml: an entry is
// wrapped in mc:AlternateContent with xmlns:mc on the wrapper and xmlns:hs
// on mc:Choice, so the hs: prefix is bound only inside the Choice branch.
const MC = 'http://schemas.openxmlformats.org/markup-compatibility/2006'
const HS = 'http://schemas.haansoft.com/office/spreadsheet/8.0'
const SML = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'

const wrap = (choice: string, fallback: string): string =>
  `<mc:AlternateContent xmlns:mc="${MC}"><mc:Choice xmlns:hs="${HS}" Requires="hs">${choice}</mc:Choice>` +
  `<mc:Fallback>${fallback}</mc:Fallback></mc:AlternateContent>`

const HANCOM_DXFS =
  `<styleSheet xmlns="${SML}">` +
  `<fonts count="1"><font><sz val="11"/></font></fonts>` +
  `<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>` +
  `<borders count="1"><border/></borders>` +
  `<cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellXfs>` +
  `<dxfs count="3">` +
  wrap(
    '<dxf hs:applyExtension="1"><font hs:extension="1"><b/><hs:ratio val="0"/></font></dxf>',
    '<dxf><font><b/></font></dxf>',
  ) +
  `<dxf><font><i/></font></dxf>` +
  wrap('<dxf hs:applyExtension="1"><font><u/></font></dxf>', '<dxf><font><u/></font></dxf>') +
  `</dxfs>` +
  `<tableStyles count="1"><tableStyle name="T" count="2"><tableStyleElement type="wholeTable" dxfId="1"/><tableStyleElement type="headerRow" dxfId="2"/></tableStyle></tableStyles>` +
  `</styleSheet>`

const HANCOM_FONTS_XFS =
  `<styleSheet xmlns="${SML}">` +
  `<fonts count="3"><font><sz val="11"/></font>` +
  wrap('<font hs:extension="1"><b/><sz val="20"/></font>', '<font><b/><sz val="18"/></font>') +
  `<font><sz val="9"/></font></fonts>` +
  `<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>` +
  `<borders count="1"><border/></borders>` +
  `<cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>` +
  wrap(
    '<xf numFmtId="0" fontId="1" fillId="0" borderId="0" applyFont="1" hs:applyExtension="1"/>',
    '<xf numFmtId="0" fontId="1" fillId="0" borderId="0" applyFont="1"/>',
  ) +
  `<xf numFmtId="0" fontId="2" fillId="0" borderId="0" applyFont="1"/></cellXfs>` +
  `</styleSheet>`

/// Minimal namespace-scope check: every prefixed element or attribute name
/// must be bound by an xmlns:prefix on itself or an open ancestor — what a
/// namespace-aware parser (the sidecar's roxmltree, Excel) enforces.
function unboundPrefixes(xml: string): string[] {
  const unbound: string[] = []
  const scopes: Set<string>[] = []
  for (const match of xml.matchAll(/<(\/?)([^\s/>!?]+)((?:[^>"']|"[^"]*"|'[^']*')*?)(\/?)>/g)) {
    const [, closing, name, attributes, selfClosing] = match
    if (closing) {
      scopes.pop()
      continue
    }
    const declared = new Set(
      [...attributes!.matchAll(/\sxmlns:([\w.-]+)\s*=/g)].map((declaration) => declaration[1]!),
    )
    const inScope = (prefix: string): boolean =>
      prefix === 'xml' || declared.has(prefix) || scopes.some((scope) => scope.has(prefix))
    const used = [
      name!,
      ...[...attributes!.matchAll(/\s([\w.-]+:[\w.-]+)\s*=/g)].map((attribute) => attribute[1]!),
    ]
    for (const qualified of used) {
      const colon = qualified.indexOf(':')
      if (colon <= 0) continue
      const prefix = qualified.slice(0, colon)
      if (prefix !== 'xmlns' && !inScope(prefix)) unbound.push(qualified)
    }
    if (!selfClosing) scopes.push(declared)
  }
  return unbound
}

/// Styles one cell per request in a single save over a book using `styles`:
/// the cell in row N starts in xf `base` and the save applies `style` to it.
/// Returns each cell's xf index after the save and the saved stylesheet.
async function styleCells(
  styles: string,
  requests: readonly { readonly base: number; readonly style: WorkbookStyleEdit }[],
  extra: SaveRequest = {},
): Promise<{ readonly indexes: number[]; readonly styles: string; readonly saved: SavedBook }> {
  const rows = requests
    .map(({ base }, index) => {
      const ref = `A${index + 1}`
      return `<row r="${index + 1}"><c r="${ref}"${base === 0 ? '' : ` s="${base}"`}><v>1</v></c></row>`
    })
    .join('')
  const saved = await save(book({ sheets: worksheet(`<sheetData>${rows}</sheetData>`), styles }), {
    ...extra,
    edits: requests.map(({ style }, row) => ({
      sheetName: 'Sheet1',
      row,
      column: 0,
      writeValue: false,
      cell: { value: null },
      style,
    })),
  })
  const sheet = saved.sheet()
  const indexes = requests.map((_, index) =>
    Number(new RegExp(`<c r="A${index + 1}"(?: s="(\\d+)")?`).exec(sheet)?.[1] ?? 0),
  )
  return { indexes, styles: saved.styles(), saved }
}

/// One style request: the cell's xf index after the save, and the stylesheet.
async function resolveStyle(
  styles: string,
  base: number,
  style: WorkbookStyleEdit,
): Promise<{ readonly index: number; readonly styles: string }> {
  const { indexes, styles: written } = await styleCells(styles, [{ base, style }])
  return { index: indexes[0]!, styles: written }
}

/// A conditional format on B1 whose highlight style the save interns as a new dxf.
function highlightB1(): SaveRequest {
  return {
    cfStates: [
      {
        sheetName: 'Sheet1',
        append: true,
        rules: [
          {
            ranges: [{ startRow: 0, endRow: 0, startColumn: 1, endColumn: 1 }],
            stopIfTrue: false,
            rule: {
              type: 'highlightCell',
              subType: 'number',
              operator: 'greaterThan',
              value: 5,
              style: { bg: { rgb: '#FFF2CC' } },
            },
          },
        ],
      },
    ],
  }
}

/// The dxfId the save gave B1's new conditional format.
const newDxfId = (saved: SavedBook): number =>
  Number(/<conditionalFormatting sqref="B1">[\s\S]*?dxfId="(\d+)"/.exec(saved.sheet())?.[1] ?? -1)

describe('style save on mc:AlternateContent entries (Hancom Cell)', () => {
  it('keeps a Hancom stylesheet well-formed after a style edit', async () => {
    const { styles: xml } = await resolveStyle(HANCOM_DXFS, 0, { bold: true })
    // Before the fix the Choice dxf was hoisted out of its wrapper, leaving
    // hs:applyExtension unbound: "an unknown namespace prefix 'hs'".
    expect(unboundPrefixes(xml)).toEqual([])
  })

  it('counts a wrapped entry once, so later dxfIds keep pointing at the same format', async () => {
    const { styles: xml } = await resolveStyle(HANCOM_DXFS, 0, { bold: true })
    expect(xml).toContain('<dxfs count="3">')
    // dxfId 1 is still the italic entry the table style references.
    const dxfs = /<dxfs\b[^>]*>([\s\S]*?)<\/dxfs>/.exec(xml)?.[1] ?? ''
    expect(dxfs).toContain('<dxf><font><i/></font></dxf>')
    expect(dxfs.match(/<mc:AlternateContent\b/g)).toHaveLength(2)
    // a new differential format lands after the three slots
    const { saved } = await styleCells(
      HANCOM_DXFS,
      [{ base: 0, style: { bold: true } }],
      highlightB1(),
    )
    expect(newDxfId(saved)).toBe(3)
    expect(saved.styles()).toContain('<dxfs count="4">')
  })

  it('keeps wrapped entries byte for byte', async () => {
    const { styles: xml } = await resolveStyle(HANCOM_FONTS_XFS, 0, { italic: true })
    expect(xml).toContain(
      wrap('<font hs:extension="1"><b/><sz val="20"/></font>', '<font><b/><sz val="18"/></font>'),
    )
    expect(unboundPrefixes(xml)).toEqual([])
  })

  it('derives from the indexed entry, not from a shifted neighbour', async () => {
    // xf 2 is the 9pt one; flattening put the Fallback xf (18pt bold) there.
    const { index, styles: xml } = await resolveStyle(HANCOM_FONTS_XFS, 2, { italic: true })
    expect(index).toBe(3)
    expect(xml).toContain('<cellXfs count="4">')
    expect(xml).toContain('<fonts count="4">')
    const fonts = /<fonts\b[^>]*>([\s\S]*?)<\/fonts>/.exec(xml)?.[1] ?? ''
    expect(fonts.endsWith('<font><i/><sz val="9"/></font>')).toBe(true)
  })

  it('derives a wrapped base from its Fallback, so the new entry carries no hs: markup', async () => {
    const { styles: xml } = await resolveStyle(HANCOM_FONTS_XFS, 1, { italic: true })
    const fonts = /<fonts\b[^>]*>([\s\S]*?)<\/fonts>/.exec(xml)?.[1] ?? ''
    expect(fonts.endsWith('<font><i/><b/><sz val="18"/></font>')).toBe(true)
    expect(unboundPrefixes(xml)).toEqual([])
  })

  it('keeps namespace declarations and extension attributes on the section start tag', async () => {
    const source = HANCOM_FONTS_XFS.replace(
      '<cellXfs count="3">',
      `<cellXfs count="3" xmlns:x14ac="http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac" x14ac:knownFonts="1">`,
    )
    const { styles: xml } = await resolveStyle(source, 0, { italic: true })
    expect(xml).toContain('<cellXfs count="4" xmlns:x14ac=')
    expect(xml).toContain('x14ac:knownFonts="1"')
    expect(unboundPrefixes(xml)).toEqual([])
  })
})

describe('style entry slots', () => {
  it('reads a Choice-only block as its Choice and keeps its place', async () => {
    const inner =
      `<mc:AlternateContent xmlns:mc="${MC}"><mc:Choice Requires="zz"><dxf><font><i/></font></dxf></mc:Choice></mc:AlternateContent>` +
      '<dxf><font><b/></font></dxf>'
    // two slots: a new differential format is the third
    const saved = await save(
      book({
        sheets: worksheet(),
        styles: HANCOM_DXFS.replace(
          /<dxfs count="3">[\s\S]*?<\/dxfs>/,
          `<dxfs count="2">${inner}</dxfs>`,
        ),
      }),
      highlightB1(),
    )
    expect(newDxfId(saved)).toBe(2)
    expect(saved.styles()).toContain(`<dxfs count="3">${inner}`)
    expect(resolvedStyleEntries(inner, 'dxf')).toEqual([
      '<dxf><font><i/></font></dxf>',
      '<dxf><font><b/></font></dxf>',
    ])
  })

  it('unwraps a block nested inside another', async () => {
    const inner =
      '<font><sz val="1"/></font>' +
      wrap(
        '<font><sz val="9"/></font>',
        wrap('<font><sz val="3"/></font>', '<font><sz val="2"/></font>'),
      ) +
      '<font><sz val="4"/></font>'
    // three slots: a new font is the fourth
    const { styles } = await resolveStyle(
      HANCOM_FONTS_XFS.replace(
        /<fonts count="3">[\s\S]*?<\/fonts>/,
        `<fonts count="3">${inner}</fonts>`,
      ),
      0,
      { italic: true },
    )
    expect(styles).toContain(`<fonts count="4">${inner}<font>`)
    expect(resolvedStyleEntries(inner, 'font')).toEqual([
      '<font><sz val="1"/></font>',
      '<font><sz val="2"/></font>',
      '<font><sz val="4"/></font>',
    ])
  })

  it('refuses a block that does not stand for exactly one entry', async () => {
    const source = HANCOM_FONTS_XFS.replace(
      '<font><sz val="9"/></font></fonts>',
      `<font><sz val="9"/></font><mc:AlternateContent xmlns:mc="${MC}"><mc:Fallback><font/><font/></mc:Fallback></mc:AlternateContent></fonts>`,
    )
    await expect(resolveStyle(source, 0, { italic: true })).rejects.toThrow(
      /style edits cannot be saved/,
    )
  })

  it('does not reuse a numFmtId taken by either branch of a wrapped format', async () => {
    const source = HANCOM_FONTS_XFS.replace(
      '<fonts count="3">',
      `<numFmts count="1">${wrap('<numFmt numFmtId="170" formatCode="0.0" hs:x="1"/>', '<numFmt numFmtId="165" formatCode="0.0"/>')}</numFmts><fonts count="3">`,
    )
    const { styles: xml } = await resolveStyle(source, 0, { numberFormat: '0.000' })
    expect(xml).toContain('<numFmts count="2">')
    expect(xml).toContain('<numFmt numFmtId="171" formatCode="0.000"/>')
    expect(unboundPrefixes(xml)).toEqual([])
  })
})

describe('read-only stylesheet views on wrapped entries', () => {
  it('index colors and fonts the way the sidecar does', () => {
    const formats = parseStylesheetFormats(HANCOM_FONTS_XFS)
    expect(formats.xfs).toEqual([
      { fillId: 0, fontId: 0 },
      { fillId: 0, fontId: 1 },
      { fillId: 0, fontId: 2 },
    ])
    expect(formats.fontColors).toHaveLength(3)
  })

  it('finds date cell formats at their own index', () => {
    const source = HANCOM_FONTS_XFS.replace(
      '<xf numFmtId="0" fontId="2" fillId="0" borderId="0" applyFont="1"/></cellXfs>',
      '<xf numFmtId="14" fontId="2" fillId="0" borderId="0" applyNumberFormat="1"/></cellXfs>',
    )
    expect([...dateStyleIndexes(source)]).toEqual([2])
  })
})

describe('date cell formats behind a wrapped numFmt', () => {
  // One numFmtId, two codes: the sidecar shows the Fallback's, so the text
  // read must not call the cell a date because the Choice branch is one.
  const withNumFmt = (choiceCode: string, fallbackCode: string): string =>
    HANCOM_FONTS_XFS.replace(
      '<fonts count="3">',
      `<numFmts count="1">${wrap(
        `<numFmt numFmtId="164" formatCode="${choiceCode}" hs:x="1"/>`,
        `<numFmt numFmtId="164" formatCode="${fallbackCode}"/>`,
      )}</numFmts><fonts count="3">`,
    ).replace(
      '<xf numFmtId="0" fontId="2" fillId="0" borderId="0" applyFont="1"/></cellXfs>',
      '<xf numFmtId="164" fontId="2" fillId="0" borderId="0" applyNumberFormat="1"/></cellXfs>',
    )

  it('reads the Fallback code, not the Choice one', () => {
    expect([...dateStyleIndexes(withNumFmt('yyyy-mm-dd', '0.00'))]).toEqual([])
    expect([...dateStyleIndexes(withNumFmt('0.00', 'yyyy-mm-dd'))]).toEqual([2])
  })

  it('ignores numFmt elements outside the numFmts section', () => {
    const source = HANCOM_FONTS_XFS.replace(
      '</cellXfs>',
      '</cellXfs><dxfs count="1"><dxf><numFmt numFmtId="0" formatCode="yyyy-mm-dd"/></dxf></dxfs>',
    )
    expect([...dateStyleIndexes(source)]).toEqual([])
  })
})
