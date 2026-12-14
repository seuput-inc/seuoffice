import { describe, expect, it } from 'vitest'
import { CfEditError, type CfWireRule } from '../src/gateway/xlsx-cf'
import { book, save } from './helpers/save-harness'

const SHEET = '<worksheet><sheetData/></worksheet>'

/// The worksheet a save writes when it sets the sheet's conditional formats to `rules`.
async function applyCfRules(rules: readonly CfWireRule[]): Promise<string> {
  const saved = await save(book({ sheets: SHEET }), { cfStates: [{ sheetName: 'Sheet1', rules }] })
  return saved.sheet()
}

function colorScale(stopValue: unknown): Promise<string> {
  return applyCfRules([
    {
      ranges: [{ startRow: 0, endRow: 4, startColumn: 0, endColumn: 0 }],
      stopIfTrue: false,
      rule: {
        type: 'colorScale',
        config: [
          { index: 0, value: { type: 'min' } },
          { index: 1, value: { type: 'num', value: stopValue } },
        ],
      },
    },
  ] as CfWireRule[])
}

describe('CF threshold finiteness', () => {
  it('rejects a non-numeric threshold instead of writing val="NaN"', async () => {
    await expect(colorScale('abc')).rejects.toThrow(CfEditError)
    await expect(colorScale('abc')).rejects.toThrow(/finite/)
    await expect(colorScale(Number.NaN)).rejects.toThrow(CfEditError)
    await expect(colorScale(Number.POSITIVE_INFINITY)).rejects.toThrow(CfEditError)
  })

  it('never emits val="NaN" or val="Infinity" for any rejected threshold', async () => {
    for (const bad of ['abc', Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      let xml = ''
      try {
        xml = await colorScale(bad)
      } catch {
        // throwing is the expected outcome; nothing was written
      }
      expect(xml).not.toContain('val="NaN"')
      expect(xml).not.toContain('val="Infinity"')
      expect(xml).not.toContain('val="-Infinity"')
    }
  })

  it('still writes a finite threshold', async () => {
    const xml = await colorScale(75)
    expect(xml).toContain('<cfvo type="num" val="75"/>')
    expect(xml).toContain('<cfvo type="min"/>')
  })

  it('still writes a formula threshold verbatim', async () => {
    const xml = await applyCfRules([
      {
        ranges: [{ startRow: 0, endRow: 4, startColumn: 0, endColumn: 0 }],
        stopIfTrue: false,
        rule: {
          type: 'colorScale',
          config: [
            { index: 0, value: { type: 'formula', value: '=A1*2' } },
            { index: 1, value: { type: 'max' } },
          ],
        },
      },
    ])
    expect(xml).toContain('<cfvo type="formula" val="=A1*2"/>')
  })
})
