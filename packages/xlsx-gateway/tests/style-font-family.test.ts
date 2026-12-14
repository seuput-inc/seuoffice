import { describe, expect, it } from 'vitest'

import type { WorkbookStyleEdit } from '../src/shared/edit-schemas'
import { book, save, worksheet, type SaveRequest, type SavedBook } from './helpers/save-harness'

// A real Excel stylesheet: the default font carries a theme-provenance
// <scheme val="minor"/>, so the reader (and Excel) resolve the family from the
// theme and ignore the cached <name val>.
const STYLES =
  `<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` +
  `<fonts count="1"><font><sz val="11"/><color theme="1"/><name val="Calibri"/><family val="2"/><scheme val="minor"/></font></fonts>` +
  `<fills count="1"><fill><patternFill patternType="none"/></fill></fills>` +
  `<borders count="1"><border/></borders>` +
  `<cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellXfs></styleSheet>`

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

describe('font family on a scheme-derived font', () => {
  it('drops <scheme> when the family is set, so the choice is not reverted on reopen', async () => {
    const { index, styles } = await resolveStyle(STYLES, 0, { fontFamily: 'Arial' })
    expect(index).toBe(1)
    const fonts = styles.match(/<font>[\s\S]*?<\/font>/g) ?? []
    expect(fonts[1]).toContain('<name val="Arial"/>')
    // The theme scheme would otherwise resolve the family back to Calibri.
    expect(fonts[1]).not.toContain('<scheme')
  })

  it('keeps other font attributes (size, family, color) on the derived font', async () => {
    const { styles } = await resolveStyle(STYLES, 0, { fontFamily: 'Arial' })
    const fonts = styles.match(/<font>[\s\S]*?<\/font>/g) ?? []
    expect(fonts[1]).toContain('<sz val="11"/>')
    expect(fonts[1]).toContain('<family val="2"/>')
    expect(fonts[1]).toContain('<color theme="1"/>')
  })

  it('leaves the base font untouched', async () => {
    const { styles } = await resolveStyle(STYLES, 0, { fontFamily: 'Arial' })
    const fonts = styles.match(/<font>[\s\S]*?<\/font>/g) ?? []
    expect(fonts[0]).toContain('<name val="Calibri"/>')
    expect(fonts[0]).toContain('<scheme val="minor"/>')
  })
})
