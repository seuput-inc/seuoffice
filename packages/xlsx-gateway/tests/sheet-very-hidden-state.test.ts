import { describe, expect, it } from 'vitest'

import { parseSheetElements } from '../src/gateway/xlsx-sheets'
import { book, save } from './helpers/save-harness'

const BOOK = book({
  workbookHead: '<bookViews><workbookView activeTab="2"/></bookViews>',
  sheets: [
    { name: 'A' },
    { name: 'B', attributes: ' state="hidden"' },
    { name: 'C', attributes: ' state="veryHidden"' },
  ],
})

const WORKBOOK = BOOK.get('xl/workbook.xml') as string

const plan = (hiddenChanges: { sheetName: string; hidden: boolean }[]) => ({
  renames: [],
  additions: [],
  removals: [],
  order: ['A', 'B', 'C'],
  hiddenChanges,
})

const workbookAfter = async (hiddenChanges: { sheetName: string; hidden: boolean }[]) =>
  (await save(BOOK, { sheetPlan: plan(hiddenChanges) })).workbook()

describe('veryHidden sheet state', () => {
  it('parses the tri-state', () => {
    expect(parseSheetElements(WORKBOOK).map((e) => [e.hidden, e.veryHidden])).toEqual([
      [false, false],
      [true, false],
      [true, true],
    ])
  })

  it('survives visibility changes on other sheets and points activeTab off it', async () => {
    const result = await workbookAfter([{ sheetName: 'B', hidden: false }])
    expect(result).toContain('<sheet name="B" sheetId="2" r:id="rId2"/>')
    expect(result).toContain('<sheet name="C" sheetId="3" state="veryHidden" r:id="rId3"/>')
    expect(result).toContain('activeTab="2"')
  })

  it('is not downgraded by a redundant hide of the sheet itself', async () => {
    const result = await workbookAfter([{ sheetName: 'C', hidden: true }])
    expect(result).toContain('<sheet name="C" sheetId="3" state="veryHidden" r:id="rId3"/>')
  })

  it('clears the state only on an explicit unhide', async () => {
    const result = await workbookAfter([{ sheetName: 'C', hidden: false }])
    expect(result).toContain('<sheet name="C" sheetId="3" r:id="rId3"/>')
  })
})
