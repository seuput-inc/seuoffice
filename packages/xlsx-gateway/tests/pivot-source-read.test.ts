import { describe, expect, it } from 'vitest'

import type { SheetPivotAddition } from '../src/gateway/xlsx-gateway'
import { book, save } from './helpers/save-harness'

const WORKSHEET = `<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>Region</t></is></c><c r="B1" t="inlineStr"><is><t>Product</t></is></c><c r="C1" t="inlineStr"><is><t>Amount</t></is></c></row>
    <row r="2"><c r="A2" t="inlineStr"><is><t>East</t></is></c><c r="B2" s="1"/><c r="C2"><v>9</v></c></row>
  </sheetData>
</worksheet>`

function addition(): SheetPivotAddition {
  return {
    sheetName: 'Data',
    sourceSheetName: 'Data',
    sourceArea: { startRow: 0, startColumn: 0, endRow: 1, endColumn: 2 },
    location: { startRow: 0, startColumn: 4, endRow: 2, endColumn: 5 },
    name: 'Pivot1',
    fieldNames: ['Region', 'Product', 'Amount'],
    rowFieldIndices: [0],
    rowItems: ['East'],
    values: [{ fieldIndex: 1, agg: 'sum' }],
  }
}

async function cacheRecords(): Promise<string> {
  const saved = await save(book({ sheets: [{ name: 'Data', xml: WORKSHEET }] }), {
    pivotAdditions: [addition()],
  })
  return saved.text('xl/pivotCache/pivotCacheRecords1.xml')
}

describe('pivot source cell reads', () => {
  it('keeps a self-closing styled blank cell from absorbing the next cell', async () => {
    const records = await cacheRecords()
    expect(records).toContain('count="1"')
    expect(records).toContain('<r><x v="0"/><m/><n v="9"/></r>')
  })
})
