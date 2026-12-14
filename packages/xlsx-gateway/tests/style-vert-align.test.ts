import { describe, expect, it } from 'vitest'

import type { WorkbookStyleEdit } from '../src/shared/edit-schemas'
import { book, save, worksheet } from './helpers/save-harness'

const STYLES = `<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellXfs></styleSheet>`

/// A1 holds a number in the default style; each save styles it again.
const SHEET = worksheet('<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>')

function styleEdit(style: WorkbookStyleEdit) {
  return { sheetName: 'Sheet1', row: 0, column: 0, writeValue: false, cell: { value: null }, style }
}

const styleIndex = (sheet: string): number =>
  Number(/<c r="A1"(?: s="(\d+)")?/.exec(sheet)?.[1] ?? 0)

describe('whole-cell vertAlign', () => {
  it('writes <vertAlign> into a derived font and null removes it', async () => {
    const first = await save(book({ sheets: SHEET, styles: STYLES }), {
      edits: [styleEdit({ vertAlign: 'superscript' })],
    })
    const superscript = styleIndex(first.sheet())
    expect(superscript).toBe(1)
    const fonts = first.styles().match(/<font>[\s\S]*?<\/font>/g) ?? []
    expect(fonts[1]).toContain('<vertAlign val="superscript"/>')
    expect(fonts[1]).toContain('<name val="Calibri"/>')

    const styled = book({ sheets: first.sheet(), styles: first.styles() })
    const sub = await save(styled, { edits: [styleEdit({ vertAlign: 'subscript' })] })
    const subscript = styleIndex(sub.sheet())
    const base = await save(
      book({
        sheets: sub.sheet().replace(/ s="\d+"/, ` s="${superscript}"`),
        styles: sub.styles(),
      }),
      { edits: [styleEdit({ vertAlign: null })] },
    )
    const baseline = styleIndex(base.sheet())
    const after = base.styles().match(/<font>[\s\S]*?<\/font>/g) ?? []
    expect(after.filter((font) => font.includes('<vertAlign val="subscript"/>'))).toHaveLength(1)
    expect(subscript).not.toBe(baseline)
    expect(after[0]).not.toContain('vertAlign')
    expect(after.filter((font) => font.includes('vertAlign'))).toHaveLength(2)
  })
})
