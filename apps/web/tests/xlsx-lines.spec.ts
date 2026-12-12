import { readFileSync } from 'node:fs'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { strFromU8, strToU8, unzipSync, zipSync } from 'fflate'
import { select } from './xlsx-grid'

const sheetPath = 'xl/worksheets/sheet1.xml'

// Fixed 18pt rows and 10.5-character columns in Calibri 11 give the pointer
// tests a 24 by 84 CSS pixel grid, with a 46 by 20 pixel header.
function fixture({ autoFit = false } = {}): Buffer {
  const source = new URL('../../sheets/fixtures/generated/compatibility-edit.xlsx', import.meta.url)
  const parts = unzipSync(readFileSync(source))
  const styles = 'xl/styles.xml'
  parts[styles] = strToU8(
    strFromU8(parts[styles]!).replace(
      '<font/>',
      '<font><sz val="11"/><name val="Calibri"/></font>',
    ),
  )
  // AutoFit never shrinks a column below the sheet default. Give it
  // something wider than that default, outside the drag destination.
  const label = autoFit ? '<c r="A5" t="inlineStr"><is><t>Quarterly sales figures</t></is></c>' : ''
  parts[sheetPath] =
    strToU8(`<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
    <sheetFormatPr defaultRowHeight="18" customHeight="1" defaultColWidth="10.5"/>
    <sheetData>
      <row r="1"><c r="A1"><v>32</v></c><c r="B1"><v>7</v></c></row>
      <row r="2"><c r="A2"><v>4</v></c><c r="B2"><v>8</v></c></row>
      <row r="3"><c r="A3"><v>23</v></c><c r="B3"><v>9</v></c></row>
      <row r="4"><c r="E4"><f>SUM($B$1:B3)</f><v>24</v></c></row>
      <row r="5" ht="48" customHeight="1">${label}</row>
    </sheetData>
  </worksheet>`)
  return Buffer.from(zipSync(parts))
}

async function open(page: Page, buffer = fixture()) {
  await page.goto('/')
  await page.locator('#edit').check()
  await page.setInputFiles('#file', {
    name: 'lines.xlsx',
    mimeType: 'application/octet-stream',
    buffer,
  })
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.locator('footer.status-bar')).toContainText('모두 로드', { timeout: 30_000 })
  return frame
}

// Inspect the workbook through the same readout as the selection tool.
async function values(frame: FrameLocator, address: string) {
  return frame.locator('body').evaluate((_, range) => {
    const control = (window as unknown as Record<string, (r: unknown) => unknown>)
      .__seuofficeControl!
    control({ cmd: 'goto', target: { kind: 'range', range } })
    const reply = control({ cmd: 'selection' }) as { result?: { values?: unknown[][] } }
    return reply.result?.values
  }, address)
}

async function save(page: Page) {
  await expect(page.locator('#status')).toContainText('저장 안 함')
  const event = page.waitForEvent('download')
  await page.locator('#save').click()
  const bytes = readFileSync((await (await event).path())!)
  return { bytes, xml: strFromU8(unzipSync(bytes)[sheetPath]!) }
}

async function grid(frame: FrameLocator) {
  const canvases = await frame.locator('#univer-container canvas').all()
  const boxes = await Promise.all(canvases.map((canvas) => canvas.boundingBox()))
  const box = boxes.find(
    (candidate) => candidate && candidate.width > 500 && candidate.height > 300,
  )
  if (!box) throw new Error('no sheet canvas')
  return box
}

test('ribbon line edits shift the selected span and formula once through history and save', async ({
  page,
}) => {
  const frame = await open(page)
  await select(frame, 'A2:A3')
  await frame.getByRole('button', { name: '행 삽입', exact: true }).click()
  await expect.poll(() => values(frame, 'A4:A5')).toEqual([[4], [23]])
  const { x, y } = await grid(frame)
  await page.mouse.click(x + 80, y + 32)
  await page.keyboard.press('ControlOrMeta+z')
  await expect.poll(() => values(frame, 'A2:A3')).toEqual([[4], [23]])
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await expect.poll(() => values(frame, 'A4:A5')).toEqual([[4], [23]])

  await select(frame, 'B1:D1')
  await frame.getByRole('button', { name: '열 삽입', exact: true }).click()
  await expect.poll(() => values(frame, 'E1')).toEqual([[7]])
  const saved = await save(page)
  expect(saved.xml).toMatch(/<c r="H6"[^>]*><f[^>]*>SUM\(\$E\$1:E5\)<\/f>/)
  const reopened = await open(page, saved.bytes)
  await expect.poll(() => values(reopened, 'H6')).toEqual([[24]])

  await select(reopened, 'B1:D1')
  await reopened.getByRole('button', { name: '열 삭제', exact: true }).click()
  await expect.poll(() => values(reopened, 'B1')).toEqual([[7]])
  await select(reopened, 'A2:A3')
  await reopened.getByRole('button', { name: '행 삭제', exact: true }).click()
  await expect.poll(() => values(reopened, 'A2:A3')).toEqual([[4], [23]])
  expect((await save(page)).xml).toMatch(/<c r="E4"[^>]*><f[^>]*>SUM\(\$B\$1:B3\)<\/f>/)
})

test('header menus insert below and to the right', async ({ page }) => {
  const frame = await open(page)
  const { x, y } = await grid(frame)
  const insert = async (dx: number, dy: number, label: RegExp) => {
    const item = frame.getByText(label).first()
    await expect(async () => {
      await page.mouse.click(x + dx, y + dy)
      await page.mouse.click(x + dx, y + dy, { button: 'right' })
      await expect(item).toBeVisible({ timeout: 2000 })
    }).toPass({ timeout: 12_000 })
    // The number input in the middle only edits the count.
    await item.click({ position: { x: 8, y: 10 } })
  }
  await insert(22, 32, /^아래에/)
  await expect.poll(() => values(frame, 'A3')).toEqual([[4]])
  await insert(80, 10, /^오른쪽에/)
  await expect.poll(() => values(frame, 'C3')).toEqual([[8]])
  const saved = await save(page)
  expect(saved.xml).toContain('SUM($C$1:C4)')
})

test('Delete and Backspace clear the entire selection and Ctrl+Y redoes it', async ({ page }) => {
  const frame = await open(page)
  const empty = [
    [null, null],
    [null, null],
  ]
  for (const key of ['Delete', 'Backspace']) {
    await select(frame, 'A1:B2')
    await page.keyboard.press(key)
    await expect.poll(() => values(frame, 'A1:B2')).toEqual(empty)
    await page.keyboard.press('ControlOrMeta+z')
    await expect
      .poll(() => values(frame, 'A1:B2'))
      .toEqual([
        [32, 7],
        [4, 8],
      ])
  }
  await page.keyboard.press('Control+y')
  await expect.poll(() => values(frame, 'A1:B2')).toEqual(empty)
  const reopened = await open(page, (await save(page)).bytes)
  await expect.poll(() => values(reopened, 'A1:B2')).toEqual(empty)
  expect(await values(reopened, 'A3:B3')).toEqual([[23, 9]])
})

test('sorting reorders whole records and the filter survives a save', async ({ page }) => {
  const frame = await open(page)
  const choose = async (name: string) => {
    await select(frame, 'A1:B3')
    await frame.getByRole('button', { name: '정렬 및 필터', exact: true }).click()
    await frame.getByRole('option', { name, exact: true }).click()
  }
  await choose('오름차순 정렬')
  const sorted = [
    [4, 8],
    [23, 9],
    [32, 7],
  ]
  await expect.poll(() => values(frame, 'A1:B3')).toEqual(sorted)
  await choose('필터')
  const saved = await save(page)
  expect(saved.xml).toContain('<autoFilter ref="A1:B3"')
  const reopened = await open(page, saved.bytes)
  await expect.poll(() => values(reopened, 'A1:B3')).toEqual(sorted)
})

test('hide and unhide rows and columns across a save', async ({ page }) => {
  const frame = await open(page)
  await select(frame, 'B2')
  await page.keyboard.press('ControlOrMeta+9')
  await select(frame, 'B1')
  await page.keyboard.press('ControlOrMeta+0')
  const saved = await save(page)
  const hiddenRow = /<row\b(?=[^>]*\br="2")[^>]*\bhidden="1"/
  const hiddenColumn = /<col\b(?=[^>]*\bmin="2")[^>]*\bhidden="1"/
  expect(saved.xml).toMatch(hiddenRow)
  expect(saved.xml).toMatch(hiddenColumn)
  const reopened = await open(page, saved.bytes)
  await select(reopened, 'A1:C3')
  await page.keyboard.press('ControlOrMeta+Shift+9')
  await select(reopened, 'A1:C3')
  await page.keyboard.press('ControlOrMeta+Shift+0')
  const visible = await save(page)
  expect(visible.xml).not.toMatch(hiddenRow)
  expect(visible.xml).not.toMatch(hiddenColumn)
})

// At 100% zoom with A1 in view, getCellRect includes the headers and
// is relative to the sheet canvas. Read values without moving the selection
// while Univer is completing a drag.
function fillState(frame: FrameLocator) {
  return frame.locator('body').evaluate(() => {
    type Sheet = {
      getRange(address: string): {
        getCellRect(): DOMRectReadOnly
        getValues(): unknown[][]
      }
    }
    const { univerAPI } = (
      window as unknown as {
        __seuofficeDebug: { univerAPI: { getActiveWorkbook(): { getActiveSheet(): Sheet } } }
      }
    ).__seuofficeDebug
    const sheet = univerAPI.getActiveWorkbook().getActiveSheet()
    const first = sheet.getRange('A1').getCellRect()
    const last = sheet.getRange('A4').getCellRect()
    const tall = sheet.getRange('A5').getCellRect()
    return {
      left: first.left,
      top: first.top,
      right: first.right,
      bottom: first.bottom,
      targetY: (last.top + last.bottom) / 2,
      rowBottom: tall.bottom,
      width: first.width,
      height: tall.height,
      values: sheet.getRange('A1:A4').getValues(),
    }
  })
}

test('fill handle and header double-clicks change saved values and dimensions', async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.assign(window, { __seuofficeDebugHooks: true })
  })
  const frame = await open(page, fixture({ autoFit: true }))
  await select(frame, 'A1')
  const { x, y } = await grid(frame)
  // Header resize targets are created on the first pointer move. Enter
  // the target on a second move and verify the hit before pressing.
  const hover = async (dx: number, dy: number, cursor: string) => {
    await expect
      .poll(async () => {
        await page.mouse.move(x + dx - 1, y + dy - 1)
        await page.mouse.move(x + dx, y + dy)
        return frame
          .locator('#univer-container canvas')
          .evaluateAll((canvases) => canvases.map((canvas) => getComputedStyle(canvas).cursor))
      })
      .toContain(cursor)
  }
  const before = await fillState(frame)
  await hover(before.right, before.bottom, 'crosshair')
  await page.mouse.down()
  await page.mouse.move(x + before.right, y + before.bottom + 8, { steps: 3 })
  await page.mouse.move(x + before.right - 4, y + before.targetY, { steps: 12 })
  await page.mouse.up()
  await expect.poll(async () => (await fillState(frame)).values).toEqual([[32], [32], [32], [32]])
  await hover(before.right, before.top / 2, 'col-resize')
  await page.mouse.dblclick(x + before.right, y + before.top / 2)
  await expect.poll(async () => (await fillState(frame)).width).toBeGreaterThan(before.width)
  const after = await fillState(frame)
  await hover(after.left / 2, after.rowBottom, 'row-resize')
  await page.mouse.dblclick(x + after.left / 2, y + after.rowBottom)
  await expect.poll(async () => (await fillState(frame)).height).toBeLessThan(after.height)
  const saved = await save(page)
  expect(saved.xml).toMatch(/<col\b(?=[^>]*\bmin="1")[^>]*\bwidth="/)
  expect(saved.xml).not.toMatch(/<row\b(?=[^>]*\br="5")[^>]*\bht="48"/)
  expect(await values(await open(page, saved.bytes), 'A4')).toEqual([[32]])
})

test('whole header selections copy and paste as rows and columns', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const frame = await open(page)
  const { x, y } = await grid(frame)
  const copy = async (sx: number, sy: number, dx: number, dy: number) => {
    await page.evaluate(() => navigator.clipboard.writeText('pending'))
    await page.mouse.click(x + sx, y + sy)
    await page.keyboard.press('ControlOrMeta+c')
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).not.toBe('pending')
    await page.mouse.click(x + dx, y + dy)
    await page.keyboard.press('ControlOrMeta+v')
  }
  await copy(22, 32, 22, 104)
  await expect.poll(() => values(frame, 'A4:B4')).toEqual([[32, 7]])
  await copy(80, 10, 250, 10)
  await expect.poll(() => values(frame, 'C1:C4')).toEqual([[32], [4], [23], [32]])
  const reopened = await open(page, (await save(page)).bytes)
  await expect.poll(() => values(reopened, 'C4')).toEqual([[32]])
})
