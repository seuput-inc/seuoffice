import { describe, expect, it } from 'vitest'

import type { HyperlinkEdit } from '@seuoffice/xlsx-gateway/gateway/xlsx-hyperlinks'
import { book, save } from '../../../packages/xlsx-gateway/tests/helpers/save-harness'

const WORKSHEET =
  '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"' +
  ' xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">' +
  '<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>' +
  '<pageMargins left="0.7"/></worksheet>'

const RELS =
  '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' +
  '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
  '<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://old.example" TargetMode="External"/>' +
  '</Relationships>'

const SHEET_RELS = 'xl/worksheets/_rels/sheet1.xml.rels'

/// Saves `edits` on Sheet1 holding `worksheetXml` (and `relsXml` when the
/// sheet has a relationships part), and reads back what the save wrote: the
/// worksheet, the sheet's relationships part (null when the package has
/// none) and whether the save rewrote or created it.
async function applyHyperlinkEdits(
  worksheetXml: string,
  relsXml: string | null,
  edits: readonly HyperlinkEdit[],
) {
  const saved = await save(
    book({
      sheets: [
        { name: 'Sheet1', xml: worksheetXml, ...(relsXml === null ? {} : { rels: relsXml }) },
      ],
    }),
    { hyperlinkEdits: [{ sheetName: 'Sheet1', edits }] },
  )
  return {
    worksheetXml: saved.sheet(),
    relsXml: saved.maybeText(SHEET_RELS) ?? null,
    relsChanged: saved.plan.replaced.has(SHEET_RELS) || saved.plan.added.has(SHEET_RELS),
  }
}

describe('applyHyperlinkEdits', () => {
  it('adds an external link, creating the hyperlinks section and the rels file', async () => {
    const patch = await applyHyperlinkEdits(WORKSHEET, null, [
      { row: 0, column: 0, target: 'https://example.com/a&b' },
    ])
    expect(patch.worksheetXml).toContain(
      '<hyperlinks><hyperlink ref="A1" r:id="rId1"/></hyperlinks><pageMargins',
    )
    expect(patch.relsChanged).toBe(true)
    expect(patch.relsXml).toContain('Target="https://example.com/a&amp;b" TargetMode="External"')
  })

  it('allocates a fresh id when an existing numeric id exceeds the safe integer range', async () => {
    const rels = RELS.replace('rId3', 'rId9007199254740992')
    const patch = await applyHyperlinkEdits(WORKSHEET, rels, [
      { row: 0, column: 0, target: 'https://new.example' },
    ])
    expect(patch.worksheetXml).toContain('r:id="rId1"')
    expect(patch.relsXml).toContain('Id="rId1"')
    expect(patch.relsXml).toContain('Id="rId9007199254740992"')
  })

  it('expands a self-closing relationships root before adding a link', async () => {
    const patch = await applyHyperlinkEdits(
      WORKSHEET,
      '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>',
      [{ row: 0, column: 0, target: 'https://example.com' }],
    )
    expect(patch.relsXml).toContain('<Relationship Id="rId1"')
    expect(patch.relsXml).toContain('</Relationships>')
  })
  it('writes an internal anchor as a location attribute with no rel', async () => {
    const patch = await applyHyperlinkEdits(WORKSHEET, null, [
      { row: 1, column: 1, target: "#'My Sheet'!B2" },
    ])
    expect(patch.worksheetXml).toContain(`<hyperlink ref="B2" location="'My Sheet'!B2"/>`)
    expect(patch.relsChanged).toBe(false)
    expect(patch.relsXml).toBeNull()
  })

  it('replaces an existing link and drops its now-unused rel', async () => {
    const withLink = WORKSHEET.replace(
      '<pageMargins',
      '<hyperlinks><hyperlink ref="A1" r:id="rId3"/></hyperlinks><pageMargins',
    )
    const patch = await applyHyperlinkEdits(withLink, RELS, [
      { row: 0, column: 0, target: 'https://new.example' },
    ])
    // The old rel is dropped first, freeing its id space — rId1 is reused.
    expect(patch.worksheetXml).toContain('<hyperlink ref="A1" r:id="rId1"/>')
    expect(patch.relsXml).not.toContain('https://old.example')
    expect(patch.relsXml).toContain('Id="rId1" Type=')
    expect(patch.relsXml).toContain('Target="https://new.example"')
  })

  it('removes a link, its rel, and an emptied hyperlinks section', async () => {
    const withLink = WORKSHEET.replace(
      '<pageMargins',
      '<hyperlinks><hyperlink ref="A1" r:id="rId3"/></hyperlinks><pageMargins',
    )
    const patch = await applyHyperlinkEdits(withLink, RELS, [{ row: 0, column: 0, target: null }])
    expect(patch.worksheetXml).not.toContain('<hyperlinks')
    expect(patch.relsXml).not.toContain('rId3')
    expect(patch.relsChanged).toBe(true)
  })

  it('keeps a rel still referenced by another hyperlink', async () => {
    const withLinks = WORKSHEET.replace(
      '<pageMargins',
      '<hyperlinks><hyperlink ref="A1" r:id="rId3"/><hyperlink ref="B1" r:id="rId3"/></hyperlinks><pageMargins',
    )
    const patch = await applyHyperlinkEdits(withLinks, RELS, [{ row: 0, column: 0, target: null }])
    expect(patch.worksheetXml).toContain('<hyperlink ref="B1" r:id="rId3"/>')
    expect(patch.relsXml).toContain('rId3')
  })

  it('reclaims and allocates ids in a rels part that uses single quotes', async () => {
    // rId1 is taken by a drawing and rId3 by the link being replaced; both are
    // spelled with single quotes, which the id scan used to miss entirely.
    const singleQuoted = RELS.replace(
      '<Relationship Id="rId3"',
      "<Relationship Id='rId1' Type='drawing' Target='../drawings/drawing1.xml'/>" +
        '<Relationship Id="rId3"',
    ).replace(/="(rId\d+|https:[^"]*)"/g, "='$1'")
    const withLink = WORKSHEET.replace(
      '<pageMargins',
      '<hyperlinks><hyperlink ref="A1" r:id="rId3"/></hyperlinks><pageMargins',
    )
    const patch = await applyHyperlinkEdits(withLink, singleQuoted, [
      { row: 0, column: 0, target: 'https://new.example' },
    ])

    // The stale rel is dropped and the new one takes the next free id — never
    // rId1 again, which would duplicate the drawing's relationship.
    expect(patch.relsXml).not.toContain('https://old.example')
    expect(patch.worksheetXml).toContain('r:id="rId2"')
    const ids = [...(patch.relsXml ?? '').matchAll(/\bId=["'](rId\d+)["']/g)].map(
      (match) => match[1],
    )
    expect(ids).toEqual(['rId1', 'rId2'])
  })

  it('appends before </worksheet> when no anchor element exists', async () => {
    const bare = '<worksheet><sheetData/></worksheet>'
    const patch = await applyHyperlinkEdits(bare, null, [{ row: 0, column: 0, target: '#Data!A1' }])
    // The save declares the relationships prefix on every sheet it links
    // (ensureRelationshipNamespace), as the save did before.
    expect(patch.worksheetXml).toBe(
      '<worksheet xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheetData/><hyperlinks><hyperlink ref="A1" location="Data!A1"/></hyperlinks></worksheet>',
    )
  })
})

describe('ensureRelationshipNamespace', () => {
  it('injects xmlns:r when the root lacks it and leaves it alone otherwise', async () => {
    // An external link needs r:id, so its save declares the prefix on a root
    // that lacks it, and leaves a root that has it as it was.
    const bare = await applyHyperlinkEdits('<worksheet xmlns="x"><sheetData/></worksheet>', null, [
      { row: 0, column: 0, target: 'https://example.com' },
    ])
    expect(bare.worksheetXml).toContain(
      'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"',
    )
    const declared = await applyHyperlinkEdits(WORKSHEET, null, [
      { row: 0, column: 0, target: 'https://example.com' },
    ])
    const root = (xml: string): string => /<worksheet\b[^>]*>/.exec(xml)?.[0] ?? ''
    expect(root(declared.worksheetXml)).toBe(root(WORKSHEET))
  })
})
