import { mkdirSync } from 'node:fs'
import { dirname } from 'node:path'
import { expect, test, type FrameLocator, type Locator, type Page } from '@playwright/test'
import { strToU8, zipSync } from 'fflate'

/**
 * A failed save stays on screen with its whole text, below the ribbon, until
 * it is closed; an error toast wraps instead of being cut and can be closed
 * too. Neither may cover the ribbon's tools.
 */

const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'

/** A one-sheet workbook; `protectedSheet` locks it the way Excel's Protect Sheet does. */
function workbook(protectedSheet: boolean): Buffer {
  const files: Record<string, string> = {
    '[Content_Types].xml':
      '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' +
      '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' +
      '<Default Extension="xml" ContentType="application/xml"/>' +
      '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>' +
      '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' +
      '</Types>',
    '_rels/.rels':
      '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
      `<Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`,
    'xl/workbook.xml':
      `<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="${REL}">` +
      '<sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>',
    'xl/_rels/workbook.xml.rels':
      '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
      `<Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`,
    'xl/worksheets/sheet1.xml':
      '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' +
      '<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row></sheetData>' +
      (protectedSheet ? '<sheetProtection sheet="1" objects="1" scenarios="1"/>' : '') +
      '</worksheet>',
  }
  const entries = Object.fromEntries(
    Object.entries(files).map(([name, text]) => [name, strToU8(text)]),
  )
  return Buffer.from(zipSync(entries))
}

async function open(page: Page, buffer: Buffer): Promise<FrameLocator> {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/')
  await page.locator('#edit').setChecked(true)
  await page.setInputFiles('#file', {
    name: 'notice.xlsx',
    mimeType: 'application/octet-stream',
    buffer,
  })
  await expect(page.locator('#status')).not.toContainText('여는 중', { timeout: 30_000 })
  const frame = page.frameLocator('#viewer iframe')
  await expect(nameBox(frame)).toBeVisible({ timeout: 20_000 })
  await expect(frame.locator('footer.status-bar')).toContainText('모두 로드', { timeout: 20_000 })
  return frame
}

const nameBox = (frame: FrameLocator) => frame.locator('input.univer-appearance-none').first()
const saveButton = (frame: FrameLocator) =>
  frame.getByRole('button', { name: /^저장 ?\((⌘|Ctrl\+)S\)( \(Alt\+\d\))?$/ })

async function typeInto(page: Page, frame: FrameLocator, cell: string, text: string) {
  await nameBox(frame).fill(cell)
  await nameBox(frame).press('Enter')
  await nameBox(frame).blur()
  await page.keyboard.type(text)
  await page.keyboard.press('Enter')
}

/** Neither box overlaps the other. */
async function expectApart(a: Locator, b: Locator) {
  const one = (await a.boundingBox())!
  const two = (await b.boundingBox())!
  const width = Math.min(one.x + one.width, two.x + two.width) - Math.max(one.x, two.x)
  const height = Math.min(one.y + one.height, two.y + two.height) - Math.max(one.y, two.y)
  expect(width > 0 && height > 0, `${JSON.stringify(one)} overlaps ${JSON.stringify(two)}`).toBe(
    false,
  )
}

/** Every line of the element's text is drawn inside it: nothing scrolled out or cut. */
async function expectWhole(text: Locator) {
  const fits = await text.evaluate((node) => {
    const box = node.getBoundingClientRect()
    const host = node.parentElement!.getBoundingClientRect()
    return (
      node.scrollWidth <= node.clientWidth + 1 &&
      node.scrollHeight <= node.clientHeight + 1 &&
      box.right <= host.right + 1 &&
      box.bottom <= host.bottom + 1
    )
  })
  expect(fits).toBe(true)
}

/** Every line of the element's text ends at a space or at the end: no word is split across lines. */
async function expectBreaksBetweenWords(text: Locator) {
  const splits = await text.evaluate((node) => {
    const content = node.firstChild as Text
    const value = content.data
    const range = document.createRange()
    const tops: number[] = []
    for (let index = 0; index < value.length; index += 1) {
      range.setStart(content, index)
      range.setEnd(content, index + 1)
      tops.push(range.getClientRects()[0]?.top ?? Number.NaN)
    }
    const found: string[] = []
    for (let index = 1; index < value.length; index += 1) {
      const wrapped = tops[index]! - tops[index - 1]! > 1
      if (wrapped && !/\s/.test(value[index - 1]!) && !/\s/.test(value[index]!)) {
        found.push(`${value.slice(Math.max(0, index - 6), index)}|${value.slice(index, index + 6)}`)
      }
    }
    return found
  })
  expect(splits).toEqual([])
}

/** The element is drawn in the error tone: red text on a fill whose red leads. */
async function expectErrorTone(element: Locator) {
  const [fill, ink] = await element.evaluate((node) => {
    const style = getComputedStyle(node)
    const channels = (color: string) =>
      color
        .match(/\d+(\.\d+)?/g)!
        .slice(0, 3)
        .map(Number)
    return [channels(style.backgroundColor), channels(style.color)]
  })
  expect(fill[0]!).toBeGreaterThan(Math.max(fill[1]!, fill[2]!))
  expect(ink[0]! - Math.max(ink[1]!, ink[2]!)).toBeGreaterThan(60)
}

/** Where a visual check of this spec can be found (set SEUOFFICE_UX_CAPTURES to keep them). */
async function capture(page: Page, name: string) {
  const dir = process.env.SEUOFFICE_UX_CAPTURES
  if (!dir) return
  const path = `${dir}/${name}`
  mkdirSync(dirname(path), { recursive: true })
  await page.screenshot({ path })
}

const LONG_REASON =
  'The save target refused the workbook because the storage quota of this folder is used up; ' +
  'free some space or choose another folder, then save again. Nothing in the open workbook was lost.'

test('a failed save stays below the ribbon in the error tone with its whole text until it is closed', async ({
  page,
}) => {
  await page.addInitScript((message) => {
    if (window !== window.top) return
    window.addEventListener('message', (event) => {
      const data = event.data as { source?: string; type?: string; saveId?: number } | null
      if (data?.source !== 'seuoffice' || data.type !== 'save') return
      event.stopImmediatePropagation()
      ;(event.source as Window).postMessage(
        { source: 'seuoffice', version: 1, type: 'save_failed', saveId: data.saveId, message },
        event.origin,
      )
    })
  }, LONG_REASON)
  const frame = await open(page, workbook(false))
  await expect(async () => {
    await typeInto(page, frame, 'C3', 'kept')
    await expect(saveButton(frame)).toBeEnabled({ timeout: 2000 })
  }).toPass({ timeout: 15_000 })
  await saveButton(frame).click()

  const notice = frame.locator('.sheet-notices .csv-empty-notice').filter({ hasText: LONG_REASON })
  await expect(notice).toBeVisible()
  // still there long after a toast would have gone
  await page.waitForTimeout(5000)
  await expect(notice).toBeVisible()
  await expect(notice).toHaveClass(/\berror\b/)
  await expectErrorTone(notice)
  await expectWhole(notice.locator('span').first())
  await expectBreaksBetweenWords(notice.locator('span').first())
  await expectApart(notice, frame.locator('.ribbon').first())
  await capture(page, 'after-sheet-error-notice-1440.png')

  await notice.getByRole('button', { name: '닫기' }).click()
  await expect(notice).toHaveCount(0)
})

test('an error toast wraps below the ribbon and closes', async ({ page }) => {
  const frame = await open(page, workbook(true))
  const toast = frame.locator('.app-toast.error')
  await expect(async () => {
    await typeInto(page, frame, 'C3', 'blocked')
    await expect(toast).toBeVisible({ timeout: 2000 })
  }).toPass({ timeout: 15_000 })
  // held while pointed at, so the checks below see it whatever the timing
  await toast.hover()
  await expect(toast).toHaveClass(/\bshow\b/)
  await expectWhole(toast.locator('.app-toast-text'))
  const ribbon = frame.locator('.ribbon').first()
  await expectApart(toast, ribbon)
  // a long message takes more than one line rather than one cut line
  const lines = await toast
    .locator('.app-toast-text')
    .evaluate(
      (node) => node.getBoundingClientRect().height / parseFloat(getComputedStyle(node).lineHeight),
    )
  expect(lines).toBeGreaterThan(1.5)
  await expectBreaksBetweenWords(toast.locator('.app-toast-text'))
  // held past the 4 s an error toast otherwise stays, and fully drawn
  await page.waitForTimeout(4500)
  await expect(toast).toHaveCSS('opacity', '1')
  await capture(page, 'after-sheet-toast-wrap-1440.png')

  await toast.getByRole('button', { name: '닫기' }).click()
  await expect(toast).toHaveCount(0)
})
