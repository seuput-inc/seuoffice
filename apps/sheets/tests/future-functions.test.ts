import { describe, expect, it } from 'vitest'

import {
  spillsDynamicArray,
  withFutureFunctionMarkers,
} from '@seuoffice/xlsx-gateway/gateway/future-functions'
import { book, save, worksheet } from '../../../packages/xlsx-gateway/tests/helpers/save-harness'

describe('withFutureFunctionMarkers', () => {
  it('prefixes future functions for storage', () => {
    expect(withFutureFunctionMarkers('MINIFS(C7:C10,C7:C10,">0")')).toBe(
      '_xlfn.MINIFS(C7:C10,C7:C10,">0")',
    )
    expect(withFutureFunctionMarkers('IFS(A1>0,STDEV.P(B:B),TRUE,0)')).toBe(
      '_xlfn.IFS(A1>0,_xlfn.STDEV.P(B:B),TRUE,0)',
    )
  })

  it('marks worksheet-scope dynamic-array functions with _xlws', () => {
    expect(withFutureFunctionMarkers('SORT(FILTER(A:A,B:B>0))')).toBe(
      '_xlfn._xlws.SORT(_xlfn._xlws.FILTER(A:A,B:B>0))',
    )
  })

  it('canonicalizes lowercase and mixed-case calls', () => {
    expect(withFutureFunctionMarkers('minifs(A:A,A:A,">0")')).toBe('_xlfn.MINIFS(A:A,A:A,">0")')
    expect(withFutureFunctionMarkers('XLookup(1,A:A,B:B)')).toBe('_xlfn.XLOOKUP(1,A:A,B:B)')
    expect(withFutureFunctionMarkers('sum(A1:A3)')).toBe('sum(A1:A3)')
  })

  it('restores the implicit-intersection and spill storage forms', () => {
    expect(withFutureFunctionMarkers('SINGLE(A:A)+SUM(ANCHORARRAY(C3))')).toBe(
      '_xlfn.SINGLE(A:A)+SUM(_xlfn.ANCHORARRAY(C3))',
    )
  })

  it('leaves classic functions, strings, and existing markers alone', () => {
    expect(withFutureFunctionMarkers('SUM(A1:A3)+IF(B1,1,0)')).toBe('SUM(A1:A3)+IF(B1,1,0)')
    expect(withFutureFunctionMarkers('CONCATENATE("MINIFS(",A1,")")')).toBe(
      'CONCATENATE("MINIFS(",A1,")")',
    )
    expect(withFutureFunctionMarkers('_xlfn.MINIFS(A:A,A:A,">0")')).toBe(
      '_xlfn.MINIFS(A:A,A:A,">0")',
    )
  })
})

describe('spillsDynamicArray', () => {
  it('recognises spill functions at any depth, in any case, with or without markers', () => {
    expect(spillsDynamicArray('FILTER(A:A,B:B>0)')).toBe(true)
    expect(spillsDynamicArray('IFERROR(sort(unique(A1:A9)),"")')).toBe(true)
    expect(spillsDynamicArray('_xlfn._xlws.FILTER(A:A,B:B)')).toBe(true)
    expect(spillsDynamicArray('SUM(FILTER(A:A,B:B>0))')).toBe(true)
  })

  it('leaves scalar formulas and string literals alone', () => {
    expect(spillsDynamicArray('SUM(A1:A3)+XLOOKUP(1,A:A,B:B)')).toBe(false)
    expect(spillsDynamicArray('CONCAT("FILTER(",A1,")")')).toBe(false)
  })
})

describe('dynamicArrayCellMetaIndex', () => {
  const part = (types: string[], records: number[]) =>
    `<metadata><metadataTypes count="${types.length}">${types
      .map((n) => `<metadataType name="${n}" minSupportedVersion="120000"/>`)
      .join('')}</metadataTypes><cellMetadata count="${records.length}">${records
      .map((t) => `<bk><rc t="${t}" v="0"/></bk>`)
      .join('')}</cellMetadata></metadata>`

  /// The `cm` a save writes on a spilling formula it writes into A1, over a
  /// package whose metadata part is `metadataXml`; null when it writes none.
  async function dynamicArrayCellMetaIndex(metadataXml: string): Promise<number | null> {
    const saved = await save(
      book({ sheets: worksheet(), parts: { 'xl/metadata.xml': metadataXml } }),
      {
        edits: [
          {
            sheetName: 'Sheet1',
            row: 0,
            column: 0,
            writeValue: true,
            cell: { value: null, formula: 'FILTER(B:B,C:C>0)' },
          },
        ],
      },
    )
    // the formula is written as a spill: the planner looked for the record
    expect(saved.sheet()).toContain('_xlfn._xlws.FILTER(B:B,C:C&gt;0)')
    const cell = /<c r="A1"[^>]*>/.exec(saved.sheet())?.[0]
    expect(cell).toBeDefined()
    const cm = / cm="(\d+)"/.exec(cell ?? '')?.[1]
    return cm === undefined ? null : Number(cm)
  }

  it('finds the record that points at XLDAPR wherever the type sits', async () => {
    expect(await dynamicArrayCellMetaIndex(part(['XLDAPR'], [1]))).toBe(1)
    expect(await dynamicArrayCellMetaIndex(part(['XLRICHVALUE', 'XLDAPR'], [1, 2]))).toBe(2)
    expect(await dynamicArrayCellMetaIndex(part(['XLRICHVALUE', 'XLDAPR'], [2]))).toBe(1)
  })

  it('refuses when XLDAPR is absent or has no cell record', async () => {
    expect(await dynamicArrayCellMetaIndex(part(['XLRICHVALUE'], [1]))).toBeNull()
    expect(await dynamicArrayCellMetaIndex(part(['XLRICHVALUE', 'XLDAPR'], [1]))).toBeNull()
  })
})
