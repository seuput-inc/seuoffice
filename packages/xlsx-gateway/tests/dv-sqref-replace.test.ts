import { describe, expect, it } from 'vitest'
import type { DvCellArea, DvWireRule } from '../src/gateway/xlsx-dv'
import { book, save } from './helpers/save-harness'

const SHEET = '<worksheet><sheetData/></worksheet>'

async function appendOver(remove: {
  startRow: number
  endRow: number
  startColumn: number
  endColumn: number
}) {
  const existing =
    '<dataValidations count="1">' +
    '<dataValidation type="list" sqref="A1 $&amp; B1"><formula1>"x"</formula1></dataValidation>' +
    '</dataValidations>'
  return await applyDvRules(
    `${SHEET}${existing}`,
    [
      {
        ranges: [remove],
        rule: { type: 'list', formula1: '"new"' },
      },
    ],
    { append: true },
  )
}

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

describe('xlsx-dv sqref rewrite', async () => {
  it('inserts a surviving `$&` area literally instead of expanding it to the whole match', async () => {
    const xml = await appendOver({ startRow: 0, endRow: 0, startColumn: 0, endColumn: 0 })

    // The surviving areas are written back verbatim: "$&" and "B1".
    expect(xml).toContain('sqref="$&amp; B1"')
    // The whole-match expansion must NOT appear — that is the corruption.
    expect(xml).not.toContain('sqref="A1 $&amp; B1" B1"')
    const tag = /<dataValidation\b[^>]*>/.exec(xml)?.[0] ?? ''
    expect(tag).toContain('sqref="$&amp; B1"')
    expect(tag.endsWith('>')).toBe(true)
  })

  it('keeps a surviving area containing $1 literal', async () => {
    const existing =
      '<dataValidations count="1">' +
      '<dataValidation type="list" sqref="A1 $1"><formula1>"x"</formula1></dataValidation>' +
      '</dataValidations>'
    const xml = await applyDvRules(
      `${SHEET}${existing}`,
      [
        {
          ranges: [{ startRow: 0, endRow: 0, startColumn: 0, endColumn: 0 }],
          rule: { type: 'list', formula1: '"new"' },
        },
      ],
      { append: true },
    )
    expect(xml).toContain('sqref="$1"')
  })
})
