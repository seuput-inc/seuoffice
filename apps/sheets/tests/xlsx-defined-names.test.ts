import { describe, expect, it } from 'vitest'

import {
  DefinedNameError,
  type DefinedNamesState,
} from '@seuoffice/xlsx-gateway/gateway/xlsx-defined-names'
import { book, save } from '../../../packages/xlsx-gateway/tests/helpers/save-harness'

/** The workbook part a save writes when it sets the defined names of the workbook `xml`. */
async function applyDefinedNamesState(xml: string, state: DefinedNamesState): Promise<string> {
  return (
    await save(book({ parts: { 'xl/workbook.xml': xml } }), { definedNamesState: state })
  ).workbook()
}

const WORKBOOK =
  '<workbook><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets>' +
  '<definedNames>' +
  '<definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">Data!$A$1:$C$4</definedName>' +
  '<definedName name="OldName">Data!$B$2</definedName>' +
  '<definedName name="Unparseable">EXOTIC(1)</definedName>' +
  '</definedNames><calcPr/></workbook>'

describe('applyDefinedNamesState', async () => {
  it('rewrites modeled names, preserving built-ins and preserve-listed ones', async () => {
    const xml = await applyDefinedNamesState(WORKBOOK, {
      names: [
        { name: 'Revenue', formula: 'Data!$B$2:$B$9' },
        { name: 'LocalTotal', formula: 'Data!$C$1', sheetIndex: 0 },
      ],
      preserveNames: ['Unparseable'],
    })
    expect(xml).toContain('name="_xlnm._FilterDatabase"')
    expect(xml).toContain('<definedName name="Unparseable">EXOTIC(1)</definedName>')
    expect(xml).not.toContain('OldName')
    expect(xml).toContain('<definedName name="Revenue">Data!$B$2:$B$9</definedName>')
    expect(xml).toContain('<definedName name="LocalTotal" localSheetId="0">Data!$C$1</definedName>')
  })

  it('removes the section when nothing remains', async () => {
    const bare =
      '<workbook><sheets><sheet name="D"/></sheets>' +
      '<definedNames><definedName name="Gone">D!$A$1</definedName></definedNames>' +
      '<calcPr fullCalcOnLoad="1"/></workbook>'
    expect(await applyDefinedNamesState(bare, { names: [], preserveNames: [] })).toBe(
      '<workbook><sheets><sheet name="D"/></sheets><calcPr fullCalcOnLoad="1"/></workbook>',
    )
  })

  it('fills a self-closing <definedNames/> rather than appending after it', async () => {
    const exported =
      '<workbook><sheets><sheet name="D" sheetId="1" r:id="rId1"/></sheets>' +
      '<definedNames/><calcPr fullCalcOnLoad="1"/></workbook>'
    const xml = await applyDefinedNamesState(exported, {
      names: [{ name: 'N', formula: 'D!$A$1' }],
      preserveNames: [],
    })
    expect(xml.match(/<definedNames\b/g)).toHaveLength(1)
    expect(xml).toBe(
      '<workbook><sheets><sheet name="D" sheetId="1" r:id="rId1"/></sheets>' +
        '<definedNames><definedName name="N">D!$A$1</definedName></definedNames>' +
        '<calcPr fullCalcOnLoad="1"/></workbook>',
    )
  })

  it('creates the section after sheets when absent, stripping a leading =', async () => {
    const bare =
      '<workbook><sheets><sheet name="D"/></sheets><calcPr fullCalcOnLoad="1"/></workbook>'
    expect(
      await applyDefinedNamesState(bare, {
        names: [{ name: 'N', formula: '=D!$A$1' }],
        preserveNames: [],
      }),
    ).toBe(
      '<workbook><sheets><sheet name="D"/></sheets>' +
        '<definedNames><definedName name="N">D!$A$1</definedName></definedNames>' +
        '<calcPr fullCalcOnLoad="1"/></workbook>',
    )
  })

  it('escapes XML in formulas', async () => {
    const xml = await applyDefinedNamesState(WORKBOOK, {
      names: [{ name: 'Cmp', formula: 'IF(A1<5,"a & b","c")' }],
      preserveNames: [],
    })
    expect(xml).toContain('<definedName name="Cmp">IF(A1&lt;5,"a &amp; b","c")</definedName>')
  })

  it('accepts Unicode names the way Excel does', async () => {
    // Create from Selection derives names from localized headers (like the
    // CJK header below); rejecting them here would fail the whole workbook save.
    const xml = await applyDefinedNamesState(WORKBOOK, {
      names: [
        { name: '销售额', formula: 'Data!$B$2:$B$9' },
        { name: 'Umsätze_2024', formula: 'Data!$C$2:$C$9' },
        { name: '_売上', formula: 'Data!$D$2:$D$9' },
      ],
      preserveNames: [],
    })
    expect(xml).toContain('<definedName name="销售额">Data!$B$2:$B$9</definedName>')
    expect(xml).toContain('<definedName name="Umsätze_2024">Data!$C$2:$C$9</definedName>')
    expect(xml).toContain('<definedName name="_売上">Data!$D$2:$D$9</definedName>')
  })

  it('fails closed on invalid, reserved, duplicate, or conflicting names', async () => {
    const saveName = (name: string) =>
      applyDefinedNamesState(WORKBOOK, {
        names: [{ name, formula: 'Data!$A$1' }],
        preserveNames: [],
      })
    await expect(saveName('has space')).rejects.toThrow(DefinedNameError)
    await expect(saveName('A1')).rejects.toThrow(DefinedNameError)
    await expect(saveName('R1C1')).rejects.toThrow(DefinedNameError)
    await expect(saveName('true')).rejects.toThrow(DefinedNameError)
    await expect(saveName('_xlnm.Custom')).rejects.toThrow(DefinedNameError)
    await expect(
      applyDefinedNamesState(WORKBOOK, {
        names: [
          { name: 'Twice', formula: 'Data!$A$1' },
          { name: 'Twice', formula: 'Data!$A$2' },
        ],
        preserveNames: [],
      }),
    ).rejects.toThrow(/defined twice/)
    await expect(
      applyDefinedNamesState(WORKBOOK, {
        names: [{ name: 'Unparseable', formula: 'Data!$A$1' }],
        preserveNames: ['Unparseable'],
      }),
    ).rejects.toThrow(/duplicate/)
  })

  it('allows the same name in different scopes', async () => {
    const xml = await applyDefinedNamesState(WORKBOOK, {
      names: [
        { name: 'Total', formula: 'Data!$A$1' },
        { name: 'Total', formula: 'Data!$B$1', sheetIndex: 0 },
      ],
      preserveNames: [],
    })
    expect(xml).toContain('<definedName name="Total">Data!$A$1</definedName>')
    expect(xml).toContain('<definedName name="Total" localSheetId="0">Data!$B$1</definedName>')
  })
})
