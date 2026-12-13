import { readFileSync } from 'node:fs'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { strFromU8, strToU8, unzipSync, zipSync } from 'fflate'

function workbook() {
  const zip = unzipSync(
    readFileSync(
      new URL('../../sheets/fixtures/generated/compatibility-edit.xlsx', import.meta.url),
    ),
  )
  const path = 'xl/worksheets/sheet1.xml'
  zip[path] = strToU8(
    strFromU8(zip[path]!)
      .replace(
        '<sheetData>',
        `<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" state="frozen"/></sheetView></sheetViews>
      <cols><col min="1" max="1" width="21" customWidth="1"/></cols><sheetData>`,
      )
      .replace(
        '</sheetData>',
        `</sheetData><autoFilter ref="A1:C3"/>
      <mergeCells count="1"><mergeCell ref="B5:C5"/></mergeCells>
      <conditionalFormatting sqref="C1:C3"><cfRule type="expression" priority="1"><formula>C1&gt;4</formula></cfRule></conditionalFormatting>
      <dataValidations count="1"><dataValidation type="whole" sqref="C1:C3"><formula1>1</formula1><formula2>10</formula2></dataValidation></dataValidations>`,
      ),
  )
  return Buffer.from(zipSync(zip))
}

async function open(page: Page, buffer = workbook()) {
  await page.goto('/')
  await page.locator('#edit').check()
  await page.setInputFiles('#file', {
    name: 'Data.xlsx',
    mimeType: 'application/octet-stream',
    buffer,
  })
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.locator('footer.status-bar')).toContainText('모두 로드', { timeout: 25_000 })
  return frame
}

const tabs = (frame: FrameLocator) => frame.locator('[data-u-comp="slide-tab-item"]')
const tab = (frame: FrameLocator, name: string) => frame.getByRole('tab', { name, exact: true })
const item = (frame: FrameLocator, name: string) =>
  frame.getByRole('menuitem', { name, exact: true })
async function save(page: Page) {
  const download = page.waitForEvent('download', { timeout: 15000 })
  await page.locator('#save').click()
  return readFileSync(await (await download).path())
}

test('tab and ribbon copies select the new sheet, survive undo/redo and reopen with formatting', async ({
  page,
}) => {
  const frame = await open(page)
  await tab(frame, 'Data').click({ button: 'right' })
  await expect(item(frame, '시트 복사')).toBeVisible()
  await page.screenshot({ path: test.info().outputPath('sheet-basic-ops-menu.png') })
  await item(frame, '시트 복사').click()
  await expect(tab(frame, 'Data (2)')).toHaveAttribute('aria-selected', 'true')
  await page.screenshot({ path: test.info().outputPath('sheet-basic-ops-duplicate.png') })
  await page.keyboard.press('ControlOrMeta+z')
  await expect(tabs(frame)).toHaveText(['Data'])
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await expect(tab(frame, 'Data (2)')).toHaveAttribute('aria-selected', 'true')
  await frame.getByRole('button', { name: '삽입', exact: true }).click()
  await frame.getByRole('button', { name: /시트 복사/ }).click()
  await expect(tab(frame, 'Data (3)')).toHaveAttribute('aria-selected', 'true')
  const bytes = await save(page)
  const zip = unzipSync(bytes)
  for (const id of [2, 3]) {
    const xml = strFromU8(zip[`xl/worksheets/sheet${id}.xml`]!)
    for (const marker of [
      'r="A1"',
      's="1"',
      'SUM(C1:C2)',
      'ySplit="1"',
      'width="21"',
      'ht="20"',
      'mergeCell ref="B5:C5"',
      'autoFilter',
      'conditionalFormatting',
      'dataValidation ',
    ]) {
      expect(xml).toContain(marker)
    }
  }
  await expect(tabs(await open(page, bytes))).toHaveText(['Data', 'Data (2)', 'Data (3)'])
})

test('add, rename, move, tint, hide, reveal and remove sheets with a last-sheet guard', async ({
  page,
}) => {
  const frame = await open(page)
  const rightClick = async (name: string) => tab(frame, name).click({ button: 'right' })
  const ok = () => frame.locator('.sheet-tab-dialog button.primary-action').click()
  await rightClick('Data')
  await item(frame, '삭제').click()
  await expect(frame.locator('footer.status-bar')).toContainText('하나 이상')
  await frame.locator('[data-u-comp="sheet-bar-append-button"]').first().click()
  await tab(frame, 'Sheet1').dblclick()
  const editor = frame.locator('[data-u-comp="slide-tab-item"] [contenteditable="true"]')
  await editor.fill('Draft')
  await editor.press('Enter')
  await rightClick('Draft')
  await item(frame, '이름 바꾸기').click()
  await editor.fill('Budget')
  await editor.press('Enter')
  await rightClick('Budget')
  await item(frame, '이동/복사…').click()
  await frame.locator('.sheet-tab-select').selectOption({ label: 'Data' })
  await ok()
  await expect(tabs(frame)).toHaveText(['Budget', 'Data'])
  await rightClick('Budget')
  await item(frame, '탭 색').hover()
  await frame.locator('.sheet-tab-menu-pop .gcp-swatch').nth(4).click()
  await rightClick('Budget')
  await item(frame, '숨기기').click()
  await expect(tabs(frame)).toHaveText(['Data'])
  const bytes = await save(page)
  const zip = unzipSync(bytes)
  expect(strFromU8(zip['xl/workbook.xml']!)).toMatch(
    /<sheet (?=[^>]*name="Budget")[^>]*state="hidden"/,
  )
  expect(strFromU8(zip['xl/worksheets/sheet2.xml']!)).toContain('tabColor')
  await open(page, bytes)
  await rightClick('Data')
  await item(frame, '숨기기 취소…').click()
  await ok()
  await rightClick('Budget')
  await item(frame, '삭제').click()
  await frame
    .getByRole('button', { name: '삭제', exact: true })
    .filter({ visible: true })
    .last()
    .click()
  await expect(tabs(frame)).toHaveText(['Data'])
  await page.keyboard.press('ControlOrMeta+z')
  await expect(tabs(frame)).toHaveText(['Budget', 'Data'])
  await page.keyboard.press('ControlOrMeta+y')
  await expect(tabs(frame)).toHaveText(['Data'])
})
