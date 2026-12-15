/**
 * The pivot engine is Rust (crates/xlsx-pivot) behind a JSON boundary
 * (domain/pivot-wasm.ts). What JSON cannot hold must still cross as the
 * TypeScript held it: holes and undefined cells keep their place, -0, NaN and
 * the infinities stay numbers, errors keep their classes and fields, and a
 * date text that names its zone falls in the host's local month.
 */
import { describe, expect, it } from 'vitest'

import { PivotRefreshError, recomputePivotData } from '../src/domain/pivot-engine'
import {
  evaluatePivotFormula,
  parsePivotFormula,
  PivotFormulaError,
} from '../src/domain/pivot-formula'
import { groupValue, parseDateParts } from '../src/domain/pivot-grouping'
import { buildPivotLayout, PivotLayoutError } from '../src/domain/pivot-layout'
import type { PivotDefinition } from '../src/gateway/xlsx-pivot'

describe('values JSON cannot hold', () => {
  it('reads a hole in a source row as a blank cell at its own column', () => {
    // eslint-disable-next-line no-sparse-arrays
    const sparse = ['East', , 7] as unknown as string[]
    const layout = buildPivotLayout([['Region', 'Product', 'Amount'], sparse, ['East', 'A', 3]], {
      rowFields: ['Region', 'Product'],
      values: [{ field: 'Amount', agg: 'sum' }],
    })
    expect(layout.definition.rowLevelItems[1]).toEqual(['', 'A'])
    expect(layout.matrix.at(-1)).toEqual(['Grand Total', '', 10])
  })

  it('keeps -0, NaN and the infinities numbers both ways', () => {
    const negate = parsePivotFormula('-Amount', ['Amount'])
    expect(
      Object.is(
        evaluatePivotFormula(negate, () => 0),
        -0,
      ),
    ).toBe(true)
    const double = parsePivotFormula('Amount*2', ['Amount'])
    expect(evaluatePivotFormula(double, () => Infinity)).toBe(Infinity)
    expect(evaluatePivotFormula(double, () => -Infinity)).toBe(-Infinity)
    expect(evaluatePivotFormula(double, () => NaN)).toBeNaN()
  })

  it('groups an undefined value as a blank one', () => {
    expect(groupValue({ kind: 'range', rangeStep: 10 }, undefined)).toEqual({
      label: '',
      sort: null,
    })
    expect(groupValue({ kind: 'range', rangeStep: 10, rangeStart: undefined }, 15)).toEqual({
      label: '10-20',
      sort: 10,
    })
  })
})

describe('errors', () => {
  it('throws the layout error with its code and the values of its message', () => {
    const error = (() => {
      try {
        buildPivotLayout(
          [
            ['Region', 'Amount'],
            ['East', 1],
          ],
          {
            rowFields: ['Nope'],
            values: [{ field: 'Amount', agg: 'sum' }],
          },
        )
      } catch (thrown) {
        return thrown
      }
    })()
    expect(error).toBeInstanceOf(PivotLayoutError)
    expect(error).toMatchObject({
      code: 'fieldNotHeader',
      params: { label: 'Nope' },
      message: 'Field "Nope" is not a source header.',
      name: 'PivotLayoutError',
    })
  })

  it('throws the formula and refresh errors as their classes', () => {
    expect(() => parsePivotFormula('Amount+', ['Amount'])).toThrow(PivotFormulaError)
    const definition = {
      firstDataRow: 1,
      firstDataCol: 1,
      fields: [{ name: 'Region', sharedItems: ['East'] }],
      fieldItems: [[{ x: 0, hidden: false }]],
      rowFields: [0],
      colFields: [],
      rowLines: [],
      colLines: [],
      dataFields: [],
      pageFields: [],
      unsupported: [],
    } as unknown as PivotDefinition
    expect(() => recomputePivotData(definition, [['Other'], ['East']])).toThrow(PivotRefreshError)
  })

  it('parses a formula nested deeper than any call stack', () => {
    const depth = 100_000
    const ast = parsePivotFormula(`${'('.repeat(depth)}Amount${')'.repeat(depth)}`, ['Amount'])
    expect(evaluatePivotFormula(ast, () => 4)).toBe(4)
  })
})

describe('local time', () => {
  it('reads a date text with a zone in the host local month', () => {
    for (const text of [
      'Thu, 01 Feb 2024 03:00:00 GMT',
      'Sun Mar 31 2024 23:30:00 GMT-0500',
      'Mar 5, 2024',
    ]) {
      const local = new Date(Date.parse(text))
      expect(parseDateParts(text)).toEqual({
        year: local.getFullYear(),
        month: local.getMonth() + 1,
      })
    }
  })

  it('reads year-month digits and serials without the host zone', () => {
    expect(parseDateParts('2024-03-31T23:30:00-05:00')).toEqual({ year: 2024, month: 3 })
    expect(parseDateParts('2024/12/31')).toEqual({ year: 2024, month: 12 })
    expect(parseDateParts(60)).toEqual({ year: 1900, month: 2 })
    expect(parseDateParts(61)).toEqual({ year: 1900, month: 3 })
  })
})
