/**
 * The renderer runs the pivot engine (crates/xlsx-pivot) in its embedded
 * sheet-ops reactor; every other host runs it in the wasm engine. Both are the
 * same crate, so a pivot answers the same on either.
 */
import { afterEach, expect, it } from 'vitest'

import { recomputePivotData } from '@seuoffice/xlsx-gateway/domain/pivot-engine'
import { parseDateParts } from '@seuoffice/xlsx-gateway/domain/pivot-grouping'
import { buildPivotLayout, PivotLayoutError } from '@seuoffice/xlsx-gateway/domain/pivot-layout'
import { setPivotEngineHost } from '@seuoffice/xlsx-gateway/domain/pivot-wasm'
import { parseCsv } from '@seuoffice/xlsx-gateway/gateway/csv-import'
import { formulaReads } from '@seuoffice/xlsx-gateway/gateway/formula-reads'
import { setGatewayHost } from '@seuoffice/xlsx-gateway/gateway/gateway-wasm'
import { xmlElements } from '@seuoffice/xlsx-gateway/gateway/xlsx-xml-scan'
import { installPivotEngineHost } from '../src/renderer/pivot-engine-host'

const GRID = [
  ['Region', 'When', 'Amount'],
  ['East', 'Thu, 01 Feb 2024 03:00:00 GMT', 10],
  ['West', '2024-03-05', -0],
  ['East', 'Mar 5, 2024', 2.5],
  ['West', '', null],
]

function answers(): unknown {
  const layout = buildPivotLayout(GRID, {
    rowFields: ['Region'],
    columnField: 'When',
    values: [
      { field: 'Amount', agg: 'sum' },
      { field: 'Amount', agg: 'min', showDataAs: 'percentOfRow' },
    ],
    groupings: [{ kind: 'date', field: 'When', dateUnit: 'month' }],
  })
  let refused: unknown
  try {
    buildPivotLayout(GRID, { rowFields: ['Nope'], values: [{ field: 'Amount', agg: 'sum' }] })
  } catch (error) {
    refused = error instanceof PivotLayoutError ? [error.code, error.params, error.message] : error
  }
  return { layout, refused, date: parseDateParts('Sun Mar 31 2024 23:30:00 GMT-0500') }
}

afterEach(() => {
  setPivotEngineHost(null)
  setGatewayHost(null)
})

it('preserves XML offsets, formula reads and quoted rows across both hosts', () => {
  const element = '<x:item label="&amp;">😀</x:item>'
  const xml = `<x:root><!--😀-->${element}</x:root>`
  function read() {
    const elements = xmlElements(xml, 'item')
    expect(elements.map(({ start, end }) => xml.slice(start, end))).toEqual([element])
    return {
      elements,
      reads: formulaReads("=SUM(A1,'First sheet'!B2)"),
      rows: parseCsv('a,"b\nc"\r\n1,2'),
    }
  }
  const engine = read()
  installPivotEngineHost()
  expect(read()).toStrictEqual(engine)
})

it('answers the same in the renderer reactor as in the wasm engine', () => {
  const engine = answers()
  installPivotEngineHost()
  expect(answers()).toStrictEqual(engine)
})

it('keeps the reactor usable after a refused pivot', () => {
  installPivotEngineHost()
  expect(() => recomputePivotData({} as never, [])).toThrow(TypeError)
  expect(parseDateParts('2024/12/31')).toEqual({ year: 2024, month: 12 })
})
