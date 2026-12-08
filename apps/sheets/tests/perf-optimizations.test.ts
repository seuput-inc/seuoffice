import { describe, expect, it } from 'vitest'
import { WrapStrategy, type ICellData } from '@univerjs/core'
import {
  centerContinuousRunEnds,
  inheritedWrapLookup,
  patchWorksheetRangeInner,
  toUniverStyle,
  withRowColOverrides,
  wrapAutoFitCells,
} from '../src/renderer/univer-sync'
import { normalizeFormulaCellsResult, normalizeRangeResult } from '../src/web/wasm-sidecar-client'

describe('wasm-sidecar-client fast response normalization', () => {
  it('defaults omitted pageSetup to null and preserves range fields', () => {
    const raw = {
      cells: [{ row: 0, column: 0, value: 'ok' }],
      rows: [],
      merges: [],
      hyperlinks: [],
      conditionalRules: [],
      autoFilter: null,
      autoFilterColumns: [],
      dataValidations: [],
      sheetProtection: null,
      rowBreaks: [],
      colBreaks: [],
      protectedRanges: [],
      indexedThroughRow: 0,
      indexingComplete: true,
    }
    const normalized = normalizeRangeResult(raw)
    expect(normalized.pageSetup).toBeNull()
    expect(normalized.cells).toHaveLength(1)
  })

  it('rejects malformed read_range and read_formula_cells envelopes', () => {
    expect(() => normalizeRangeResult(null)).toThrow(/invalid read_range/)
    expect(() => normalizeRangeResult({ cells: 'bad' })).toThrow(/malformed read_range/)
    expect(() => normalizeFormulaCellsResult(undefined)).toThrow(/invalid read_formula_cells/)
    expect(() =>
      normalizeFormulaCellsResult({ cells: [], sharedGroups: [], indexingComplete: true }),
    ).toThrow(/malformed read_formula_cells/)
  })
})

describe('univer-sync memoized style and range patching invariants', () => {
  it('isolates toUniverStyle callers from in-place mutations like withRowColOverrides', () => {
    const xf = { fontFamily: 'Calibri', fontSize: 11, bold: false } as never
    const first = withRowColOverrides(toUniverStyle(xf), new Set(['cl']), xf)
    expect(first.cl).toEqual({ rgb: '#000000' })
    const second = toUniverStyle(xf)
    expect(second.cl).toBeUndefined()
  })

  it('applies row/col overrides without bleeding onto banded cells or corrupting shared styles', () => {
    let written: ICellData[][] | undefined
    const worksheet = {
      getRange: () => ({
        setValues: (matrix: ICellData[][]) => {
          written = matrix
        },
      }),
      getSheet: () => ({ getMergedCell: () => null, getColumnWidth: () => 64 }),
    } as never
    const styles = [
      { fontFamily: 'Calibri', fontSize: 11 },
      { fontFamily: 'Arial', fontSize: 10, wrapText: true },
    ] as never[]
    const cells = [
      { row: 0, column: 0, value: 'Header', styleIndex: 1 },
      { row: 1, column: 0, value: 42, styleIndex: 1 },
      { row: 2, column: 0, value: 'Outside', styleIndex: 1 },
    ] as never[]
    const tables = [
      {
        range: { startRow: 0, endRow: 1, startColumn: 0, endColumn: 0 },
        headerRowCount: 1,
        showRowStripes: true,
        showColumnStripes: false,
        styleName: 'TableStyleMedium9',
        headerFill: '#4472C4',
        headerFontColor: '#FFFFFF',
        stripeFill: '#D9E1F2',
      },
    ] as never[]
    patchWorksheetRangeInner(
      worksheet,
      undefined,
      { startRow: 0, endRow: 2, startColumn: 0, endColumn: 0 },
      cells,
      styles,
      tables,
      [],
      null,
      false,
      undefined,
      new Set(['cl', 'bg']),
    )
    expect(written).toBeDefined()
    // Header gets table fill + white font, NOT overridden by black bleed override
    expect((written![0]![0]!.s as Record<string, unknown>).bg).toEqual({ rgb: '#4472C4' })
    expect((written![0]![0]!.s as Record<string, unknown>).cl).toEqual({ rgb: '#FFFFFF' })
    // Numeric wrap cell in table gets numericNoWrap CLIP + stripe fill + bleed override for cl
    expect((written![1]![0]!.s as Record<string, unknown>).tb).toBe(WrapStrategy.CLIP)
    expect((written![1]![0]!.s as Record<string, unknown>).bg).toEqual({ rgb: '#D9E1F2' })
    expect((written![1]![0]!.s as Record<string, unknown>).cl).toEqual({ rgb: '#000000' })
    // Cell outside table gets bleed override for cl without mutating cached base style
    expect((written![2]![0]!.s as Record<string, unknown>).cl).toEqual({ rgb: '#000000' })
    expect(toUniverStyle(styles[1] as never).cl).toBeUndefined()
  })

  it('skips centerContinuous scan when styles lack centerContinuous and detects runs when present', () => {
    const plainStyles = [{ horizontalAlignment: 'left' }] as never[]
    const range = { startRow: 0, endRow: 0, startColumn: 0, endColumn: 2 }
    expect(
      centerContinuousRunEnds(
        [{ row: 0, column: 0, value: 'Title', styleIndex: 0 }] as never[],
        range,
        plainStyles,
      ).size,
    ).toBe(0)

    const ccStyles = [{ horizontalAlignment: 'centerContinuous' }] as never[]
    const ends = centerContinuousRunEnds(
      [
        { row: 0, column: 0, value: 'Title', styleIndex: 0 },
        { row: 0, column: 1, value: null, styleIndex: 0 },
        { row: 0, column: 2, value: null, styleIndex: 0 },
      ] as never[],
      range,
      ccStyles,
    )
    expect(ends.get(0)?.get(0)).toBe(2)
  })

  it('preserves last-span-wins precedence in cached inheritedWrapLookup and clamps merges in wrapAutoFitCells', () => {
    const styles = [{ wrapText: false }, { wrapText: true }] as never[]
    const lookup = inheritedWrapLookup(
      styles,
      [{ row: 5, hidden: false, styleIndex: 0 }] as never[],
      [
        { startColumn: 0, endColumn: 5, hidden: false, styleIndex: 1 },
        { startColumn: 2, endColumn: 3, hidden: false, styleIndex: 0 },
      ] as never[],
    )
    expect(lookup(0, 1)).toBe(true)
    expect(lookup(0, 2)).toBe(false)
    expect(lookup(0, 2)).toBe(false)
    expect(lookup(5, 1)).toBe(false)

    // Huge merge spanning rows 0..100000 must still clamp cleanly to range 10..12
    const qualifying = wrapAutoFitCells(
      [
        { row: 10, column: 0, value: 'merged', styleIndex: 1 },
        { row: 11, column: 1, value: 'wraps', styleIndex: 1 },
      ] as never[],
      styles,
      [],
      [],
      false,
      15,
      { startRow: 10, endRow: 12, startColumn: 0, endColumn: 2 },
      [{ startRow: 0, endRow: 100_000, startColumn: 0, endColumn: 0 }],
    )
    expect(qualifying.has(10)).toBe(false)
    expect(qualifying.get(11)).toEqual([1])
  })
})
