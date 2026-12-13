import { readFileSync } from 'node:fs'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { strFromU8, strToU8, unzipSync, zipSync } from 'fflate'
import { select } from './xlsx-grid'

function fixture() {
  const parts = unzipSync(
    readFileSync(
      new URL('../../sheets/fixtures/generated/compatibility-edit.xlsx', import.meta.url),
    ),
  )
  const sheet = 'xl/worksheets/sheet1.xml'
  parts[sheet] = strToU8(
    strFromU8(parts[sheet]!)
      .replace('<c r="B3"><f>SUM(C1:C2)</f><v>5', '<c r="B3" s="1"><f>C1+$C1+C$1+$C$1</f><v>20')
      .replace(
        '</sheetData>',
        '</sheetData><mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells>',
      ),
  )
  return Buffer.from(zipSync(parts))
}

test.beforeEach(async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.addInitScript(() => {
    Object.assign(window, { __seuofficeDebugHooks: true })
  })
})

async function open(page: Page, buffer = fixture()) {
  await page.goto('/')
  await page.locator('#edit').check()
  await page.setInputFiles('#file', {
    name: 'clipboard.xlsx',
    mimeType: 'application/octet-stream',
    buffer,
  })
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.locator('footer.status-bar')).toContainText('모두 로드', { timeout: 30_000 })
  return frame
}

// The debug facade reads the canvas content. Every change goes through the UI.
function read(frame: FrameLocator, address: string) {
  return frame.locator('body').evaluate((_, address) => {
    type Cell = {
      getValue(): unknown
      getFormula(): string
      getCellStyleData(): { bl?: number } | null
      isMerged(): boolean
    }
    const { univerAPI } = (
      window as unknown as {
        __seuofficeDebug: {
          univerAPI: {
            getActiveWorkbook(): { getActiveSheet(): { getRange(address: string): Cell } }
          }
        }
      }
    ).__seuofficeDebug
    const cell = univerAPI.getActiveWorkbook().getActiveSheet().getRange(address)
    return {
      value: cell.getValue() ?? null,
      formula: cell.getFormula() || '',
      bold: cell.getCellStyleData()?.bl === 1,
      merged: cell.isMerged(),
    }
  }, address)
}

async function copy(
  page: Page,
  frame: FrameLocator,
  address: string,
  action: 'c' | 'x' | 'ribbon' = 'c',
) {
  await select(frame, address)
  await page.evaluate(() => navigator.clipboard.writeText('pending'))
  if (action === 'ribbon') await frame.locator('button[data-tip^="복사 "]').first().click()
  else await page.keyboard.press('ControlOrMeta+' + action)
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).not.toBe('pending')
}

async function save(page: Page) {
  await expect(page.locator('#status')).toContainText('저장 안 함')
  const download = page.waitForEvent('download')
  await page.locator('#save').click()
  return readFileSync((await (await download).path())!)
}

test('keyboard paste copies merged ranges, styles and mixed references and moves cut cells', async ({
  page,
}) => {
  let frame = await open(page)
  await copy(page, frame, 'A1:C3')
  await select(frame, 'A6')
  await page.keyboard.press('ControlOrMeta+v')
  const pasted = { value: 20, formula: '=C6+$C6+C$1+$C$1', bold: true }
  await expect.poll(() => read(frame, 'B8')).toMatchObject(pasted)
  await expect.poll(() => read(frame, 'A6:B6')).toMatchObject({ merged: true, value: 'Hello' })
  await page.screenshot({ path: test.info().outputPath('sheet-basic-ops-paste.png') })
  await page.keyboard.press('ControlOrMeta+z')
  await expect.poll(() => read(frame, 'B8')).toMatchObject({ formula: '', value: null })
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await expect.poll(() => read(frame, 'B8')).toMatchObject(pasted)
  await copy(page, frame, 'C6', 'x')
  await select(frame, 'E6')
  await page.keyboard.press('ControlOrMeta+v')
  await expect.poll(() => read(frame, 'E6')).toMatchObject({ value: 5 })
  await expect.poll(() => read(frame, 'C6')).toMatchObject({ value: null })
  await expect.poll(() => read(frame, 'B8')).toMatchObject({ formula: '=E6+$E6+C$1+$C$1' })
  await page.keyboard.press('ControlOrMeta+z')
  await expect.poll(() => read(frame, 'C6')).toMatchObject({ value: 5 })
  await expect.poll(() => read(frame, 'B8')).toMatchObject(pasted)
  const saved = await save(page)
  frame = await open(page, saved)
  await expect.poll(() => read(frame, 'B8')).toMatchObject(pasted)
  await expect.poll(() => read(frame, 'A6:B6')).toMatchObject({ merged: true, value: 'Hello' })
})

test('ribbon paste special and context menu respect the requested part of a cell', async ({
  page,
}) => {
  const frame = await open(page)
  await copy(page, frame, 'B3', 'ribbon')
  for (const [cell, label] of [
    ['D3', '값만'],
    ['E3', '수식만'],
    ['C1', '서식만'],
  ] as const) {
    await select(frame, cell)
    await frame.locator('button.cover-select[aria-label="선택하여 붙여넣기"]').click()
    await frame.getByRole('option', { name: label, exact: true }).click()
    if (cell === 'D3')
      await expect
        .poll(() => read(frame, cell))
        .toMatchObject({ value: 20, formula: '', bold: false })
    if (cell === 'E3')
      await expect
        .poll(() => read(frame, cell))
        .toMatchObject({ formula: '=F1+$C1+F$1+$C$1', bold: false })
    if (cell === 'C1')
      await expect.poll(() => read(frame, cell)).toMatchObject({ value: 5, bold: true })
  }
  const canvases = await frame.locator('#univer-container canvas').all()
  const boxes = await Promise.all(canvases.map((c) => c.boundingBox()))
  const grid = boxes.reduce((a, b) => (b && b.height > (a?.height ?? 0) ? b : a))!
  const menu = frame.getByText('선택하여 붙여넣기…', { exact: true })
  await expect(async () => {
    await page.mouse.click(grid.x + 400, grid.y + 160)
    await page.mouse.click(grid.x + 400, grid.y + 160, { button: 'right' })
    await expect(menu).toBeVisible({ timeout: 2000 })
  }).toPass({ timeout: 10000 })
  await menu.click()
  const dialog = frame.locator('.paste-special-dialog')
  await dialog.getByRole('radio', { name: '값', exact: true }).check()
  const target = await frame.locator('input.univer-appearance-none').first().inputValue()
  await dialog.getByRole('button', { name: '확인', exact: true }).click()
  await expect.poll(() => read(frame, target)).toMatchObject({ value: 20, formula: '' })
})

test('TSV quoting, HTML cell boundaries and ribbon paste survive XLSX export', async ({ page }) => {
  let frame = await open(page)
  const text = '"line one\nline two"\t"a\tb"\t"say ""hi"""\r\n<literal>\t22\tend'
  await select(frame, 'A6')
  await page.evaluate((text) => navigator.clipboard.writeText(text), text)
  await page.keyboard.press('ControlOrMeta+v')
  await expect.poll(() => read(frame, 'C7')).toMatchObject({ value: 'end' })
  await copy(page, frame, 'A6:C7')
  await expect
    .poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe(text.replace('\r\n', '\n'))
  await select(frame, 'A9')
  await page.evaluate(() =>
    navigator.clipboard.write([
      new ClipboardItem({
        'text/plain': new Blob(['fallback'], { type: 'text/plain' }),
        'text/html': new Blob(['<table><tr><td>html</td><td>other</td></tr></table>'], {
          type: 'text/html',
        }),
      }),
    ]),
  )
  await frame.locator('button[data-tip^="붙여넣기 "]').first().click()
  await expect.poll(() => read(frame, 'A9')).toMatchObject({ value: 'html' })
  await expect.poll(() => read(frame, 'B9')).toMatchObject({ value: 'other' })
  frame = await open(page, await save(page))
  await expect.poll(() => read(frame, 'C6')).toMatchObject({ value: 'say "hi"' })
  await expect.poll(() => read(frame, 'A7')).toMatchObject({ value: '<literal>' })
  await expect.poll(() => read(frame, 'A9')).toMatchObject({ value: 'html' })
  await expect.poll(() => read(frame, 'B9')).toMatchObject({ value: 'other' })
})
