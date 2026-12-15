import { describe, expect, it } from 'vitest'
import { DvEditError } from '../src/gateway/xlsx-dv'
import { book, save } from './helpers/save-harness'

const SHEET = '<worksheet><sheetData/></worksheet>'

async function formula1For(type: string, value: string): Promise<string | undefined> {
  const saved = await save(book({ sheets: SHEET }), {
    dvStates: [
      {
        sheetName: 'Sheet1',
        rules: [
          {
            ranges: [{ startRow: 0, endRow: 0, startColumn: 0, endColumn: 0 }],
            rule: { type, formula1: value },
          },
        ],
      },
    ],
  })
  const xml = saved.sheet()
  return /<formula1>(.*?)<\/formula1>/.exec(xml)?.[1]
}

describe('xlsx-dv date and time guards', async () => {
  it('accepts leap-day 2024-02-29', async () => {
    expect(await formula1For('date', '2024-02-29')).toBe('45351')
  })

  it('rejects non-leap-day 2023-02-29 with passthrough', async () => {
    expect(await formula1For('date', '2023-02-29')).toBe('2023-02-29')
  })

  it('rejects month 13 with passthrough', async () => {
    expect(await formula1For('date', '2024-13-01')).toBe('2024-13-01')
  })

  it('rejects 24:00 with passthrough', async () => {
    expect(await formula1For('time', '24:00')).toBe('24:00')
  })

  it('converts a valid datetime to a serial spot-check', async () => {
    expect(await formula1For('date', '2024-01-01 12:00:00')).toBe('45292.5')
  })

  it('converts a valid time to a fraction', async () => {
    expect(await formula1For('time', '12:00')).toBe('0.5')
  })

  it('rejects a pre-1900 date instead of storing a 19xx serial', async () => {
    // Date.UTC reads 0099 as 1999, which stored 36161 — a valid-looking
    // serial for the wrong date. Excel's epoch starts at 1900-01-01, so
    // there is no serial to write and the save must say so.
    await expect(formula1For('date', '0099-01-01')).rejects.toThrow(DvEditError)
    await expect(formula1For('date', '0099-01-01')).rejects.toThrow(/before 1900/)
    await expect(formula1For('date', '1899-12-31')).rejects.toThrow(/before 1900/)
  })

  it('still converts a 1900 date', async () => {
    // 1900-03-01 is the first day where "days since 1899-12-30" and Excel's
    // serial agree (61).
    expect(await formula1For('date', '1900-03-01')).toBe('61')
  })

  it('shifts 1900-01-01..1900-02-28 back past the phantom leap day', async () => {
    expect(await formula1For('date', '1900-01-01')).toBe('1')
    expect(await formula1For('date', '1900-02-01')).toBe('32')
    expect(await formula1For('date', '1900-02-28')).toBe('59')
  })

  it('keeps a pre-phantom datetime on the same shifted day', async () => {
    expect(await formula1For('date', '1900-02-28 12:00:00')).toBe('59.5')
  })

  it('leaves 1900-03-01 and later on the linear count', async () => {
    expect(await formula1For('date', '1900-03-01 12:00:00')).toBe('61.5')
    expect(await formula1For('date', '1900-12-31')).toBe('366')
    expect(await formula1For('date', '2024-01-01')).toBe('45292')
  })
})
