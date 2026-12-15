import { describe, expect, it } from 'vitest'

import type { HyperlinkEdit } from '../src/gateway/xlsx-hyperlinks'
import { book, save } from './helpers/save-harness'

const RELS =
  '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' +
  '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
  '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>' +
  '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>' +
  '<Relationship Id=".*" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/>' +
  '</Relationships>'

const SHEET_RELS = 'xl/worksheets/_rels/sheet1.xml.rels'

function sheetWith(reference: string): string {
  return (
    '<worksheet><hyperlinks><hyperlink ref="A1" r:id="' +
    reference +
    '"/></hyperlinks><sheetData/></worksheet>'
  )
}

/// Saves `edits` on Sheet1 holding `worksheetXml` and `rels`; returns the
/// sheet's relationships part after the save and whether the save rewrote it.
async function saveLinks(worksheetXml: string, rels: string, edits: readonly HyperlinkEdit[]) {
  const saved = await save(book({ sheets: [{ name: 'Sheet1', xml: worksheetXml, rels }] }), {
    hyperlinkEdits: [{ sheetName: 'Sheet1', edits }],
  })
  return {
    relsXml: saved.maybeText(SHEET_RELS),
    relsChanged: saved.plan.replaced.has(SHEET_RELS) || saved.plan.added.has(SHEET_RELS),
  }
}

describe('xlsx-hyperlink relationship reclaim', () => {
  it('does not delete unrelated relationships when the reclaimed r:id holds regex metacharacters', async () => {
    const patch = await saveLinks(sheetWith('.*'), RELS, [
      { row: 0, column: 0, target: 'https://example.com/next' },
    ])

    expect(patch.relsChanged).toBe(true)
    // The drawing and table relationships must survive the reclaim.
    expect(patch.relsXml).toContain('relationships/drawing')
    expect(patch.relsXml).toContain('relationships/table')
    // The reclaimed hyperlink relationship is gone.
    expect(patch.relsXml).not.toContain('Id=".*"')
    // Exactly one hyperlink relationship remains: the newly allocated one.
    expect(patch.relsXml!.match(/relationships\/hyperlink/g) ?? []).toHaveLength(1)
  })

  it('still reclaims a well-formed r:id', async () => {
    const rels =
      '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' +
      '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
      '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>' +
      '<Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://old.example" TargetMode="External"/>' +
      '</Relationships>'
    const patch = await saveLinks(sheetWith('rId7'), rels, [
      { row: 0, column: 0, target: 'https://new.example' },
    ])
    expect(patch.relsChanged).toBe(true)
    expect(patch.relsXml).toContain('Id="rId1"')
    expect(patch.relsXml).not.toContain('https://old.example')
    expect(patch.relsXml).toContain('https://new.example')
  })
})
