import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test, type Frame, type FrameLocator, type Page } from '@playwright/test'

/**
 * A phone brings up its keyboard when a page puts focus on a field that takes text. A document
 * opened for viewing takes no text, so neither opening it nor a tap on it may leave focus on such
 * a field, in any frame; a document opened to edit still takes the caret and the typed text.
 */
const repo = fileURLToPath(new URL('../../..', import.meta.url))
const at = (path: string): string => resolve(repo, path)

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true })

interface Format {
  name: string
  file: string
  /** something the page has once the document is shown */
  reading: string
}

const FORMATS: Format[] = [
  { name: 'pdf', file: 'apps/pdf/tests/fixtures/plain-sample.pdf', reading: '.tb-page-input' },
  { name: 'docx', file: 'fixtures/generated/simple.docx', reading: '.ProseMirror' },
  {
    name: 'xlsx',
    file: 'apps/sheets/fixtures/generated/compatibility-sheets.xlsx',
    reading: '.status-bar .zoom-slider',
  },
  {
    name: 'pptx',
    file: 'packages/pptx-engine/tests/fixtures/01_standard_business.pptx',
    reading: '.reading-view',
  },
  { name: 'hwpx', file: 'apps/hwp/tests/fixtures/memo.hwpx', reading: '.hwp-editor-host iframe' },
]

/** Every frame below the launcher: the app, and for hwp the editor inside it */
const appFrames = (page: Page): Frame[] =>
  page.frames().filter((frame) => frame !== page.mainFrame())

/**
 * The focused element of each frame that takes typed text (a text field that is neither read-only
 * nor disabled, or editable content), named for the failure message. A frame whose focus is on a
 * child frame or on nothing is left to that child.
 */
async function textTargets(page: Page): Promise<string[]> {
  const found = await Promise.all(
    appFrames(page).map((frame) =>
      frame.evaluate(() => {
        const el = document.activeElement
        if (!(el instanceof HTMLElement) || el === document.body) return null
        const field =
          el instanceof HTMLTextAreaElement ||
          (el instanceof HTMLInputElement &&
            !['button', 'checkbox', 'color', 'file', 'hidden', 'image', 'radio', 'range'].includes(
              el.type,
            ))
        const takesText = field
          ? !(el as HTMLInputElement).readOnly && !(el as HTMLInputElement).disabled
          : el.isContentEditable
        if (!takesText) return null
        const label = el.getAttribute('aria-label') ?? el.dataset['uComp'] ?? ''
        return `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ''} ${label}`.trim()
      }),
    ),
  )
  return found.filter((name): name is string => name !== null)
}

async function open(
  page: Page,
  file: string,
  edit: boolean,
  reading: string,
): Promise<FrameLocator> {
  const problems: string[] = []
  page.on('pageerror', (error) => problems.push(error.message))
  await page.goto('/')
  await page.locator('#edit').setChecked(edit)
  await page.setInputFiles('#file', {
    name: file.split('/').pop()!,
    mimeType: 'application/octet-stream',
    buffer: readFileSync(at(file)),
  })
  await expect(page.locator('#status')).not.toContainText('여는 중', { timeout: 40_000 })
  await expect(page.locator('#status')).not.toContainText('오류')
  const app = page.frameLocator('#viewer iframe')
  await expect(app.locator(reading).first()).toBeAttached({ timeout: 30_000 })
  // the apps hand focus to their editors a while after the document shows
  await page.waitForTimeout(4000)
  expect(problems).toEqual([])
  return app
}

/** The middle of the document's surface, where a reader taps */
async function documentPoint(page: Page, format: string): Promise<{ x: number; y: number }> {
  const surface =
    format === 'hwpx'
      ? page
          .frameLocator('#viewer iframe')
          .frameLocator('.hwp-editor-host iframe')
          .locator('.document-page-canvas')
          .first()
      : page.locator('#viewer iframe')
  const box = (await surface.boundingBox())!
  return { x: box.x + box.width / 2, y: box.y + Math.min(box.height / 2, 300) }
}

for (const format of FORMATS) {
  test(`${format.name} opened for viewing takes no text on open or on a tap`, async ({ page }) => {
    await open(page, format.file, false, format.reading)
    expect(await textTargets(page), 'focus after opening').toEqual([])

    const point = await documentPoint(page, format.name)
    await page.touchscreen.tap(point.x, point.y)
    await page.waitForTimeout(600)
    expect(await textTargets(page), 'focus after a tap on the document').toEqual([])
    await page.touchscreen.tap(point.x - 40, point.y + 60)
    await page.waitForTimeout(600)
    expect(await textTargets(page), 'focus after a second tap').toEqual([])

    // a pointer that is a mouse (a narrow desktop window) brings no text field either
    await page.mouse.click(point.x + 30, point.y - 30)
    await page.waitForTimeout(600)
    expect(await textTargets(page), 'focus after a click on the document').toEqual([])
  })
}

/** The cell reference above the grid */
const nameBox = (app: FrameLocator) => app.locator('[data-u-comp="defined-name"] input').first()

test('xlsx opened for viewing still selects a cell on a tap', async ({ page }) => {
  const app = await open(
    page,
    'apps/sheets/fixtures/generated/compatibility-sheets.xlsx',
    false,
    '.status-bar .zoom-slider',
  )
  const before = await nameBox(app).inputValue()
  const point = await documentPoint(page, 'xlsx')
  await page.touchscreen.tap(point.x, point.y)
  await expect(nameBox(app)).not.toHaveValue(before)
  expect(await textTargets(page)).toEqual([])
})

/**
 * The text the page puts on the clipboard for the next Copy, through a copy event (the hwp editor)
 * or the Clipboard API (Univer), which is recorded here instead of reaching the system clipboard
 */
async function copied(frame: Frame, copy: (modifier: string) => Promise<void>): Promise<string> {
  await frame.evaluate(() => {
    const record = (text: string): void => {
      document.documentElement.dataset['copied'] = text
    }
    window.addEventListener('copy', (event) => {
      const text = event.clipboardData?.getData('text/plain')
      if (text) record(text)
    })
    navigator.clipboard.writeText = async (text) => record(text)
    navigator.clipboard.write = async (items) => {
      for (const item of items) {
        if (item.types.includes('text/plain'))
          record(await (await item.getType('text/plain')).text())
      }
    }
  })
  // an app reads Ctrl or Cmd by its user agent or its platform, which disagree in an emulated
  // browser: the keys go with both
  for (const modifier of ['Control', 'Meta']) await copy(modifier)
  await expect
    .poll(() => frame.evaluate(() => document.documentElement.dataset['copied'] ?? null))
    .not.toBeNull()
  return frame.evaluate(() => document.documentElement.dataset['copied'] ?? '')
}

test('xlsx opened for viewing copies the cells with a click and the keys', async ({ page }) => {
  await open(
    page,
    'apps/sheets/fixtures/generated/compatibility-sheets.xlsx',
    false,
    '.status-bar .zoom-slider',
  )
  const point = await documentPoint(page, 'xlsx')
  const text = await copied(appFrames(page)[0]!, async (modifier) => {
    await page.mouse.click(point.x, point.y)
    await page.keyboard.press(`${modifier}+a`)
    await page.keyboard.press(`${modifier}+c`)
  })
  expect(text).not.toBe('')
})

test('hwpx opened for viewing copies the text with a click and the keys', async ({ page }) => {
  await open(page, 'apps/hwp/tests/fixtures/memo.hwpx', false, '.hwp-editor-host iframe')
  const studio = page.frames().find((frame) => frame.url().includes('/studio/'))!
  const point = await documentPoint(page, 'hwpx')
  const text = await copied(studio, async (modifier) => {
    await page.mouse.click(point.x, point.y)
    await page.keyboard.press(`${modifier}+a`)
    await page.keyboard.press(`${modifier}+c`)
  })
  expect(text.trim()).not.toBe('')
})

const unsaved = (page: Page) =>
  expect(page.locator('#status')).toContainText('저장 안 함', { timeout: 15_000 })

test('xlsx opened to edit takes a tapped cell and typed text', async ({ page }) => {
  const app = await open(
    page,
    'apps/sheets/fixtures/generated/compatibility-edit.xlsx',
    true,
    '.status-bar .zoom-slider',
  )
  await expect(app.locator('footer.status-bar')).toContainText('모두 로드', { timeout: 20_000 })
  const point = await documentPoint(page, 'xlsx')
  await page.touchscreen.tap(point.x, point.y)
  await page.waitForTimeout(600)
  expect(await textTargets(page), 'focus after a tap on a cell').not.toEqual([])
  await page.keyboard.type('SEUTAP')
  await page.keyboard.press('Enter')
  await unsaved(page)
})

test('hwpx opened to edit takes a tapped caret and typed text', async ({ page }) => {
  await open(page, 'apps/hwp/tests/fixtures/memo.hwpx', true, '.hwp-editor-host iframe')
  const point = await documentPoint(page, 'hwpx')
  await page.touchscreen.tap(point.x, point.y)
  await page.waitForTimeout(600)
  expect(await textTargets(page), 'focus after a tap in the text').not.toEqual([])
  await page.keyboard.type('SEUTAP')
  await unsaved(page)
})
