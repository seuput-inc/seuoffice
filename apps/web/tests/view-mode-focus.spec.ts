import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test, type Frame, type FrameLocator, type Page } from '@playwright/test'

/**
 * A phone brings up its keyboard when a page puts focus on a field that takes text, even for a
 * moment. A document opened for viewing takes no text, so neither opening it nor a tap on it may
 * focus a text field or editable content in any frame, and no editable content is there at all.
 * A reader still moves, selects all and copies with a keyboard: after a click, with the keyboard
 * alone, and with a hardware keyboard after a tap. A document opened to edit still takes the caret
 * and the typed text.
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

const XLSX = 'apps/sheets/fixtures/generated/compatibility-sheets.xlsx'
const XLSX_READING = '.status-bar .zoom-slider'
const HWPX = 'apps/hwp/tests/fixtures/memo.hwpx'
/** seven pages: a page down moves the view */
const HWPX_PAGES = 'apps/hwp/tests/fixtures/caption-footnote-flow.hwpx'
const HWPX_READING = '.hwp-editor-host iframe'

const FORMATS: Format[] = [
  { name: 'pdf', file: 'apps/pdf/tests/fixtures/plain-sample.pdf', reading: '.tb-page-input' },
  { name: 'docx', file: 'fixtures/generated/simple.docx', reading: '.ProseMirror' },
  { name: 'xlsx', file: XLSX, reading: XLSX_READING },
  {
    name: 'pptx',
    file: 'packages/pptx-engine/tests/fixtures/01_standard_business.pptx',
    reading: '.reading-view',
  },
  { name: 'hwpx', file: HWPX, reading: HWPX_READING },
]

/** Every frame below the launcher: the app, and for hwp the editor inside it */
const appFrames = (page: Page): Frame[] =>
  page.frames().filter((frame) => frame !== page.mainFrame())

const studioFrame = (page: Page): Frame =>
  page.frames().find((frame) => frame.url().includes('/studio/'))!

interface FocusRecord {
  name: string
  /** a field that is neither read-only nor disabled, or editable content */
  takesText: boolean
}

/**
 * Runs in every frame before its own scripts: each focus that lands on a text field (read-only
 * ones too) or on editable content is recorded, so a focus that comes and goes between two looks
 * is not missed.
 */
function recordTextFocus(): void {
  const log: FocusRecord[] = []
  Object.assign(window, { textFocusLog: log })
  window.addEventListener(
    'focusin',
    (event) => {
      const el = event.target
      if (!(el instanceof HTMLElement)) return
      const nonText = ['button', 'checkbox', 'color', 'file', 'hidden', 'image', 'radio', 'range']
      const field =
        el instanceof HTMLTextAreaElement ||
        (el instanceof HTMLInputElement && !nonText.includes(el.type))
      if (!field && !el.isContentEditable) return
      const control = el as HTMLInputElement
      const label = el.getAttribute('aria-label') ?? el.dataset['uComp'] ?? ''
      log.push({
        name: `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ''} ${label}`.trim(),
        takesText: field ? !control.readOnly && !control.disabled : true,
      })
    },
    true,
  )
}

/** What each frame recorded since the last call, which starts the record afresh */
async function textFocus(page: Page): Promise<FocusRecord[]> {
  const logs = await Promise.all(
    appFrames(page).map((frame) =>
      frame.evaluate(() => {
        const log = (window as unknown as { textFocusLog?: FocusRecord[] }).textFocusLog ?? []
        return log.splice(0)
      }),
    ),
  )
  return logs.flat()
}

/** Editable content anywhere in the page's frames */
async function editableContent(page: Page): Promise<string[]> {
  const found = await Promise.all(
    appFrames(page).map((frame) =>
      frame.evaluate(() =>
        [...document.querySelectorAll<HTMLElement>('*')]
          .filter((el) => el.isContentEditable && !el.parentElement?.isContentEditable)
          .map((el) => `${el.tagName.toLowerCase()} ${el.getAttribute('aria-label') ?? ''}`),
      ),
    ),
  )
  return found.flat()
}

async function open(
  page: Page,
  file: string,
  edit: boolean,
  reading: string,
): Promise<FrameLocator> {
  const problems: string[] = []
  page.on('pageerror', (error) => problems.push(error.message))
  await page.addInitScript(recordTextFocus)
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

async function expectNoTextFocusOnOpenAndTaps(page: Page, format: string): Promise<void> {
  expect(await textFocus(page), 'focus while opening').toEqual([])
  expect(await editableContent(page), 'editable content').toEqual([])
  const point = await documentPoint(page, format)
  await page.touchscreen.tap(point.x, point.y)
  await page.waitForTimeout(600)
  await page.touchscreen.tap(point.x - 40, point.y + 60)
  await page.waitForTimeout(600)
  expect(await textFocus(page), 'focus on a tap').toEqual([])
  expect(await editableContent(page), 'editable content after a tap').toEqual([])
}

for (const format of FORMATS) {
  test(`${format.name} opened for viewing takes no text on open or on a tap`, async ({ page }) => {
    await open(page, format.file, false, format.reading)
    await expectNoTextFocusOnOpenAndTaps(page, format.name)

    // a mouse (a narrow desktop window) may give the hwp editor its read-only key field, which
    // takes no text; nothing that takes text is focused
    const point = await documentPoint(page, format.name)
    await page.mouse.click(point.x + 30, point.y - 30)
    await page.waitForTimeout(600)
    const clicked = await textFocus(page)
    expect(
      clicked.filter((focus) => focus.takesText),
      'focus on a click',
    ).toEqual([])
  })
}

test.describe('on an iPhone', () => {
  test.use({
    userAgent:
      'Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1',
  })

  for (const [name, file, reading] of [
    ['xlsx', XLSX, XLSX_READING],
    ['hwpx', HWPX, HWPX_READING],
  ] as const) {
    test(`${name} opened for viewing has no editable content and takes no text`, async ({
      page,
    }) => {
      await open(page, file, false, reading)
      await expectNoTextFocusOnOpenAndTaps(page, name)
      if (name === 'hwpx') {
        // the editor's iOS branch makes an editable block for its keys; a read-only one does not
        const field = studioFrame(page).getByLabel('문서 편집 입력')
        await expect(field).toHaveCount(1)
        await expect(field).toHaveJSProperty('tagName', 'TEXTAREA')
        await expect(field).toHaveJSProperty('readOnly', true)
        await expect(field).toHaveAttribute('inputmode', 'none')
      }
    })
  }

  test('hwpx opened to edit takes its keys in the iOS editable block, and typed text', async ({
    page,
  }) => {
    await open(page, HWPX, true, HWPX_READING)
    const field = studioFrame(page).getByLabel('문서 편집 입력')
    await expect(field).toHaveAttribute('contenteditable', 'true')
    const point = await documentPoint(page, 'hwpx')
    await page.touchscreen.tap(point.x, point.y)
    await page.waitForTimeout(600)
    expect((await textFocus(page)).some((focus) => focus.takesText)).toBe(true)
    await page.keyboard.type('SEUTAP')
    await expect(page.locator('#status')).toContainText('저장 안 함', { timeout: 15_000 })
  })
})

/** The cell reference above the grid */
const nameBox = (app: FrameLocator) => app.locator('[data-u-comp="defined-name"] input').first()

test('xlsx opened for viewing still selects a cell on a tap', async ({ page }) => {
  const app = await open(page, XLSX, false, XLSX_READING)
  const before = await nameBox(app).inputValue()
  const point = await documentPoint(page, 'xlsx')
  await page.touchscreen.tap(point.x, point.y)
  await expect(nameBox(app)).not.toHaveValue(before)
  expect(await textFocus(page)).toEqual([])
})

/**
 * Keys as the machine running the browser has them, Cmd on a Mac and Ctrl elsewhere: the copy
 * that the browser itself starts follows the machine, so the page is told it runs on that machine
 * too (the apps read Cmd or Ctrl from the user agent).
 */
const MAC = process.platform === 'darwin'
const MODIFIER = MAC ? 'Meta' : 'Control'

test.describe('with the keyboard of this machine', () => {
  test.use({
    userAgent: async ({ browserName }, use) => {
      const system = MAC ? 'Macintosh; Intel Mac OS X 10_15_7' : 'X11; Linux x86_64'
      await use(
        browserName === 'webkit'
          ? `Mozilla/5.0 (${system}) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15`
          : `Mozilla/5.0 (${system}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36`,
      )
    },
  })

  /**
   * The text the page puts on the clipboard for the next copy, through a copy event (the hwp
   * editor) or the Clipboard API (Univer), which is recorded here instead of reaching the system
   */
  async function recordCopies(frame: Frame): Promise<() => Promise<string>> {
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
          if (item.types.includes('text/plain')) {
            record(await (await item.getType('text/plain')).text())
          }
        }
      }
    })
    return async () => {
      await expect
        .poll(() => frame.evaluate(() => document.documentElement.dataset['copied'] ?? null))
        .not.toBeNull()
      return frame.evaluate(() => document.documentElement.dataset['copied'] ?? '')
    }
  }

  async function selectAllAndCopy(page: Page): Promise<void> {
    await page.keyboard.press(`${MODIFIER}+a`)
    await page.keyboard.press(`${MODIFIER}+c`)
  }

  /** How a reader reaches the document before the keys: a click, the keyboard alone, or a tap */
  const ENTRIES = ['a click', 'the keyboard alone', 'a tap'] as const
  type Entry = (typeof ENTRIES)[number]

  for (const entry of ENTRIES) {
    test(`xlsx opened for viewing moves and copies with the keys after ${entry}`, async ({
      page,
    }) => {
      const app = await open(page, XLSX, false, XLSX_READING)
      const frame = appFrames(page)[0]!
      const point = await documentPoint(page, 'xlsx')
      await enter(page, entry, point, () =>
        // focus on the page itself, as a Tab into the frame leaves it
        frame.evaluate(() => {
          window.focus()
          ;(document.activeElement as HTMLElement | null)?.blur()
        }),
      )
      const cell = await nameBox(app).inputValue()
      await page.keyboard.press('ArrowDown')
      await expect(nameBox(app), 'cell after a move down').not.toHaveValue(cell)
      const copied = await recordCopies(frame)
      await selectAllAndCopy(page)
      expect(await copied()).not.toBe('')
      expect((await textFocus(page)).filter((focus) => focus.takesText)).toEqual([])
    })

    test(`hwpx opened for viewing moves and copies with the keys after ${entry}`, async ({
      page,
    }) => {
      await open(page, HWPX_PAGES, false, HWPX_READING)
      const studio = studioFrame(page)
      const point = await documentPoint(page, 'hwpx')
      // a Tab into the editor lands on its page area
      await enter(page, entry, point, () => studio.locator('#scroll-container').focus())
      const scrolled = () =>
        studio.evaluate(() => document.getElementById('scroll-container')!.scrollTop)
      const top = await scrolled()
      await page.keyboard.press('PageDown')
      await expect.poll(scrolled, { message: 'page after a page down' }).toBeGreaterThan(top)
      const copied = await recordCopies(studio)
      await selectAllAndCopy(page)
      expect((await copied()).trim()).not.toBe('')
      expect((await textFocus(page)).filter((focus) => focus.takesText)).toEqual([])
    })
  }

  async function enter(
    page: Page,
    entry: Entry,
    point: { x: number; y: number },
    keyboardFocus: () => Promise<void>,
  ): Promise<void> {
    if (entry === 'a click') await page.mouse.click(point.x, point.y)
    else if (entry === 'a tap') await page.touchscreen.tap(point.x, point.y)
    else await keyboardFocus()
    await page.waitForTimeout(400)
  }
})

const unsaved = (page: Page) =>
  expect(page.locator('#status')).toContainText('저장 안 함', { timeout: 15_000 })

test('xlsx opened to edit takes a tapped cell and typed text', async ({ page }) => {
  const app = await open(
    page,
    'apps/sheets/fixtures/generated/compatibility-edit.xlsx',
    true,
    XLSX_READING,
  )
  await expect(app.locator('footer.status-bar')).toContainText('모두 로드', { timeout: 20_000 })
  const point = await documentPoint(page, 'xlsx')
  await page.touchscreen.tap(point.x, point.y)
  await page.waitForTimeout(600)
  expect(
    (await textFocus(page)).some((focus) => focus.takesText),
    'focus to type',
  ).toBe(true)
  await page.keyboard.type('SEUTAP')
  await page.keyboard.press('Enter')
  await unsaved(page)
})

test('hwpx opened to edit takes a tapped caret and typed text', async ({ page }) => {
  await open(page, HWPX, true, HWPX_READING)
  const point = await documentPoint(page, 'hwpx')
  await page.touchscreen.tap(point.x, point.y)
  await page.waitForTimeout(600)
  expect(
    (await textFocus(page)).some((focus) => focus.takesText),
    'focus to type',
  ).toBe(true)
  await page.keyboard.type('SEUTAP')
  await unsaved(page)
})
