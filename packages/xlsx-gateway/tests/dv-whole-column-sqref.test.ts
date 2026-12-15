import { describe, expect, it } from 'vitest'
import { DvEditError, type DvCellArea, type DvWireRule } from '../src/gateway/xlsx-dv'
import { book, save } from './helpers/save-harness'
import { MAX_GRID_COLUMNS, MAX_GRID_ROWS } from '../src/shared/grid-bounds'

const SHEET = '<worksheet><sheetData/></worksheet>'

function withExisting(sqref: string): string {
  return (
    `${SHEET}<dataValidations count="1">` +
    `<dataValidation type="list" sqref="${sqref}"><formula1>"old"</formula1></dataValidation>` +
    '</dataValidations>'
  )
}

const NEW_RULE = { type: 'list', formula1: '"new"' }

/// The worksheet a save writes when it sets the data validations of the
/// sheet `xml` to `rules` (append mode adds them, trimming `remove`).
async function applyDvRules(
  xml: string,
  rules: readonly DvWireRule[],
  options: { readonly append?: boolean; readonly remove?: readonly DvCellArea[] } = {},
): Promise<string> {
  const saved = await save(book({ sheets: xml }), {
    dvStates: [{ sheetName: 'Sheet1', rules, ...options }],
  })
  return saved.sheet()
}

describe('xlsx-dv whole-column / whole-row sqref matching', async () => {
  it('replaces an existing A:A rule when appending a full-column rule', async () => {
    const xml = await applyDvRules(
      withExisting('A:A'),
      [
        {
          ranges: [{ startRow: 0, endRow: MAX_GRID_ROWS - 1, startColumn: 0, endColumn: 0 }],
          rule: NEW_RULE,
        },
      ],
      { append: true },
    )
    expect(xml.match(/<dataValidation\b/g)).toHaveLength(1)
    expect(xml).not.toContain('"old"')
    expect(xml).toContain(`sqref="A1:A${MAX_GRID_ROWS}"`)
  })

  it('replaces an existing 1:1 rule when appending a full-row rule', async () => {
    const xml = await applyDvRules(
      withExisting('1:1'),
      [
        {
          ranges: [{ startRow: 0, endRow: 0, startColumn: 0, endColumn: MAX_GRID_COLUMNS - 1 }],
          rule: NEW_RULE,
        },
      ],
      { append: true },
    )
    expect(xml.match(/<dataValidation\b/g)).toHaveLength(1)
    expect(xml).toContain('sqref="A1:XFD1"')
  })

  it('keeps an existing A:A rule when the new rule covers only part of the column', async () => {
    const xml = await applyDvRules(
      withExisting('A:A'),
      [{ ranges: [{ startRow: 0, endRow: 9, startColumn: 0, endColumn: 0 }], rule: NEW_RULE }],
      { append: true },
    )
    expect(xml.match(/<dataValidation\b/g)).toHaveLength(2)
  })

  it('rejects ranges outside the worksheet grid', async () => {
    for (const range of [
      { startRow: 0, endRow: MAX_GRID_ROWS, startColumn: 0, endColumn: 0 },
      { startRow: 0, endRow: 0, startColumn: 0, endColumn: MAX_GRID_COLUMNS },
      { startRow: 0, endRow: 0, startColumn: -1, endColumn: 0 },
      { startRow: 5, endRow: 2, startColumn: 0, endColumn: 0 },
    ]) {
      await expect(applyDvRules(SHEET, [{ ranges: [range], rule: NEW_RULE }])).rejects.toThrow(
        DvEditError,
      )
    }
  })
})
