import { describe, expect, it } from 'vitest'

import {
  SheetProtectionError,
  type ProtectedRangeState,
} from '@seuoffice/xlsx-gateway/gateway/xlsx-protection'
import { book, save } from '../../../packages/xlsx-gateway/tests/helpers/save-harness'

/** The worksheet a save writes when it protects (or unprotects) the sheet `xml`. */
async function applySheetProtection(xml: string, protect: boolean): Promise<string> {
  return (
    await save(book({ sheets: xml }), {
      sheetProtections: [{ sheetName: 'Sheet1', protected: protect }],
    })
  ).sheet()
}

/** The workbook part a save writes when it locks (or unlocks) the structure of `xml`. */
async function applyWorkbookProtection(xml: string, lockStructure: boolean): Promise<string> {
  return (
    await save(book({ parts: { 'xl/workbook.xml': xml } }), {
      workbookProtectionState: { lockStructure },
    })
  ).workbook()
}

/** The worksheet a save writes when it sets the allow-edit ranges of the sheet `xml`. */
async function applyProtectedRanges(
  xml: string,
  ranges: readonly ProtectedRangeState[],
): Promise<string> {
  return (
    await save(book({ sheets: xml }), {
      protectedRangeStates: [{ sheetName: 'Sheet1', ranges }],
    })
  ).sheet()
}

const BARE = '<worksheet><sheetData/><autoFilter ref="A1:C4"/></worksheet>'

describe('applySheetProtection', async () => {
  it('inserts the element after sheetData with Excel defaults', async () => {
    expect(await applySheetProtection(BARE, true)).toBe(
      '<worksheet><sheetData/><sheetProtection sheet="1" objects="1" scenarios="1"/>' +
        '<autoFilter ref="A1:C4"/></worksheet>',
    )
  })

  it('removes an unpassworded element and is a no-op without one', async () => {
    const protectedXml = await applySheetProtection(BARE, true)
    expect(await applySheetProtection(protectedXml, false)).toBe(BARE)
    expect(await applySheetProtection(BARE, false)).toBe(BARE)
  })

  it('re-enables the sheet attribute on an existing element, keeping others', async () => {
    const xml =
      '<worksheet><sheetData/>' +
      '<sheetProtection sheet="0" formatCells="0" insertRows="0"/></worksheet>'
    expect(await applySheetProtection(xml, true)).toContain(
      '<sheetProtection sheet="1" formatCells="0" insertRows="0"/>',
    )
    const already = await applySheetProtection(xml, true)
    expect(await applySheetProtection(already, true)).toBe(already)
  })

  it('fails closed when unprotecting a password-protected sheet', async () => {
    for (const attrs of [
      'sheet="1" password="83AF"',
      'sheet="1" algorithmName="SHA-512" hashValue="x" saltValue="y" spinCount="100000"',
    ]) {
      const xml = `<worksheet><sheetData/><sheetProtection ${attrs}/></worksheet>`
      await expect(applySheetProtection(xml, false)).rejects.toThrow(SheetProtectionError)
    }
  })

  it('handles the paired-tag form', async () => {
    const xml = '<worksheet><sheetData/><sheetProtection sheet="1"></sheetProtection></worksheet>'
    expect(await applySheetProtection(xml, false)).toBe('<worksheet><sheetData/></worksheet>')
  })
})

// A save that rewrites the workbook part asks for a full recalculation on load,
// so the fixture carries that flag already and the expected parts stay exact.
const WORKBOOK =
  '<workbook><workbookPr/><bookViews><workbookView/></bookViews>' +
  '<sheets><sheet name="S1" sheetId="1" r:id="rId1"/></sheets>' +
  '<calcPr fullCalcOnLoad="1"/></workbook>'

describe('applyWorkbookProtection', async () => {
  it('inserts lockStructure before bookViews', async () => {
    expect(await applyWorkbookProtection(WORKBOOK, true)).toBe(
      '<workbook><workbookPr/><workbookProtection lockStructure="1"/>' +
        '<bookViews><workbookView/></bookViews>' +
        '<sheets><sheet name="S1" sheetId="1" r:id="rId1"/></sheets>' +
        '<calcPr fullCalcOnLoad="1"/></workbook>',
    )
  })

  it('round-trips and drops an emptied element', async () => {
    const locked = await applyWorkbookProtection(WORKBOOK, true)
    expect(await applyWorkbookProtection(locked, false)).toBe(WORKBOOK)
    expect(await applyWorkbookProtection(WORKBOOK, false)).toBe(WORKBOOK)
  })

  it('keeps unrelated protection attributes when unlocking', async () => {
    const xml = WORKBOOK.replace(
      '<bookViews>',
      '<workbookProtection lockStructure="1" lockWindows="1"/><bookViews>',
    )
    expect(await applyWorkbookProtection(xml, false)).toContain(
      '<workbookProtection lockWindows="1"/>',
    )
  })

  it('tolerates newline/tab attribute separators', async () => {
    const xml = WORKBOOK.replace(
      '<bookViews>',
      '<workbookProtection\n\tlockStructure="true"/><bookViews>',
    )
    expect(await applyWorkbookProtection(xml, false)).toBe(WORKBOOK)
    const relocked = await applyWorkbookProtection(
      WORKBOOK.replace('<bookViews>', '<workbookProtection\n\tlockStructure="0"/><bookViews>'),
      true,
    )
    expect(relocked).toContain('lockStructure="1"')
  })

  it('fails closed when unlocking a password-protected structure', async () => {
    for (const attrs of [
      'lockStructure="1" workbookPassword="83AF"',
      'lockStructure="1" workbookAlgorithmName="SHA-512" workbookHashValue="x"',
    ]) {
      const xml = WORKBOOK.replace('<bookViews>', `<workbookProtection ${attrs}/><bookViews>`)
      await expect(applyWorkbookProtection(xml, false)).rejects.toThrow(SheetProtectionError)
    }
  })
})

describe('applyProtectedRanges', async () => {
  it('inserts after sheetProtection and escapes attributes', async () => {
    const xml =
      '<worksheet><sheetData/><sheetProtection sheet="1"/>' +
      '<autoFilter ref="A1:C4"/></worksheet>'
    expect(await applyProtectedRanges(xml, [{ name: 'R&D "range"', sqref: 'A1:B4' }])).toBe(
      '<worksheet><sheetData/><sheetProtection sheet="1"/>' +
        '<protectedRanges><protectedRange sqref="A1:B4" name="R&amp;D &quot;range&quot;"/>' +
        '</protectedRanges><autoFilter ref="A1:C4"/></worksheet>',
    )
  })

  it('replaces the existing set and removes it when emptied', async () => {
    const xml =
      '<worksheet><sheetData/>' +
      '<protectedRanges><protectedRange sqref="C1" name="Old"/></protectedRanges></worksheet>'
    expect(await applyProtectedRanges(xml, [{ name: 'New', sqref: 'D2:D9' }])).toBe(
      '<worksheet><sheetData/>' +
        '<protectedRanges><protectedRange sqref="D2:D9" name="New"/></protectedRanges>' +
        '</worksheet>',
    )
    expect(await applyProtectedRanges(xml, [])).toBe('<worksheet><sheetData/></worksheet>')
  })

  it('fails closed on password- or permission-protected ranges', async () => {
    for (const attr of ['password="83AF"', 'securityDescriptor="D:(A;;CC;;;S-1-5-21-1)"']) {
      const xml =
        '<worksheet><sheetData/><protectedRanges>' +
        `<protectedRange sqref="C1" name="Locked" ${attr}/></protectedRanges></worksheet>`
      await expect(applyProtectedRanges(xml, [])).rejects.toThrow(SheetProtectionError)
    }
  })
})
