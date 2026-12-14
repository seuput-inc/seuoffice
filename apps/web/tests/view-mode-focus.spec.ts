import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { basename, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test, type Frame, type FrameLocator, type Page } from '@playwright/test'

/**
 * A phone brings up its keyboard when a page puts focus on a field that takes text, even for a
 * moment. A document opened for viewing takes no text, so neither opening it nor a tap on it may
 * focus a text field or editable content in any frame, and no editable content is there at all.
 * A reader still moves, selects all and copies with a keyboard: after a click, with the keyboard
 * alone, and with a hardware keyboard after a tap, the first key already carrying its modifiers. A
 * form field in a viewed document opens no field to type in. A document opened to edit still takes
 * the caret, the typed text and a form field's value.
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

/** A document the page is handed: a file in this repository, or the bytes of one from elsewhere */
type Source = string | { name: string; buffer: Buffer }

/**
 * A sample of the rhwp project, read from the pinned checkout the hwp editor is built from rather
 * than kept here: a one-page document of form objects whose edit field shows FIRST and SECOND
 */
function formsSample(): Source {
  const core = JSON.parse(readFileSync(at('vendor/rhwp-core/package.json'), 'utf8'))
  const checkout = at(`apps/hwp/node_modules/.cache/rhwp-studio/${core.rhwp.tag}`)
  const path = 'mydocs/pr/assets/pr_7589_form_multiline/pr7589-multiline-true.hwpx'
  const buffer = execFileSync('git', ['-C', checkout, 'show', `${core.rhwp.commit}:${path}`])
  return { name: basename(path), buffer }
}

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
  source: Source,
  edit: boolean,
  reading: string,
): Promise<FrameLocator> {
  const problems: string[] = []
  page.on('pageerror', (error) => problems.push(error.message))
  await page.addInitScript(recordTextFocus)
  await page.goto('/')
  await page.locator('#edit').setChecked(edit)
  const { name, buffer } =
    typeof source === 'string'
      ? { name: basename(source), buffer: readFileSync(at(source)) }
      : source
  await page.setInputFiles('#file', { name, mimeType: 'application/octet-stream', buffer })
  await expect(page.locator('#status')).not.toContainText('여는 중', { timeout: 40_000 })
  await expect(page.locator('#status')).not.toContainText('오류')
  const app = page.frameLocator('#viewer iframe')
  await expect(app.locator(reading).first()).toBeAttached({ timeout: 30_000 })
  // the apps hand focus to their editors a while after the document shows
  await page.waitForTimeout(4000)
  expect(problems).toEqual([])
  return app
}

/** The middle of the document's surface, where a reader taps, or as far down it as asked */
async function documentPoint(
  page: Page,
  format: string,
  down?: number,
): Promise<{ x: number; y: number }> {
  const surface =
    format === 'hwpx'
      ? page
          .frameLocator('#viewer iframe')
          .frameLocator('.hwp-editor-host iframe')
          .locator('.document-page-canvas')
          .first()
      : page.locator('#viewer iframe')
  const box = (await surface.boundingBox())!
  const y = down === undefined ? Math.min(box.height / 2, 300) : box.height * down
  return { x: box.x + box.width / 2, y: box.y + y }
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

test('docx opened for viewing keeps the text a reader selects', async ({ page }) => {
  const app = await open(page, 'fixtures/generated/simple.docx', false, '.ProseMirror')
  const paragraph = app.locator('.ProseMirror p').filter({ hasText: '第二段。' })
  // a selection made without a click, as a co-editing viewer's page shares it
  await paragraph.evaluate((el) => {
    const text = document.createTreeWalker(el, NodeFilter.SHOW_TEXT).nextNode()!
    getSelection()!.setBaseAndExtent(text, 1, text, 3)
  })
  // a caret put at the start of the document on any frame would take the selection away
  const kept = await paragraph.evaluate(
    () =>
      new Promise<string>((resolve) => {
        let frames = 0
        const tick = (): void => {
          if (++frames < 30) requestAnimationFrame(tick)
          else resolve(String(getSelection()))
        }
        requestAnimationFrame(tick)
      }),
  )
  expect(kept).toBe('二段')
})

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
const CELL = /^([A-Z]+)(\d+)$/

/** The cell one row below a cell reference */
function below(cell: string): string {
  const [, column, row] = CELL.exec(cell)!
  return `${column}${Number(row) + 1}`
}

/** The only value of the sheet the workbook opens on, in its first cell */
const XLSX_VALUE = '5'
/** Text of the first paragraph of the hwpx with notes, and of the many-page one */
const HWPX_FIRST_LINE = '본문 메모 앵커'
const HWPX_PAGES_TEXT = '가나다라 마바사 아자차카 타파하'

test('xlsx opened for viewing still selects a cell on a tap', async ({ page }) => {
  const app = await open(page, XLSX, false, XLSX_READING)
  await expect(nameBox(app)).toHaveValue('A1')
  const point = await documentPoint(page, 'xlsx')
  await page.touchscreen.tap(point.x, point.y)
  await expect(nameBox(app)).toHaveValue(CELL)
  await expect(nameBox(app)).not.toHaveValue('A1')
  expect(await textFocus(page)).toEqual([])
})

/** Where the edit field of the forms sample is drawn, as a share of its page */
async function formField(page: Page): Promise<{ x: number; y: number }> {
  const canvas = page
    .frameLocator('#viewer iframe')
    .frameLocator(HWPX_READING)
    .locator('.document-page-canvas')
    .first()
  const box = (await canvas.boundingBox())!
  return { x: box.x + box.width * 0.2016, y: box.y + box.height * 0.322 }
}

test('a form field of hwpx opened for viewing opens no field to type in', async ({ page }) => {
  await open(page, formsSample(), false, HWPX_READING)
  const field = await formField(page)
  await page.touchscreen.tap(field.x, field.y)
  await page.waitForTimeout(600)
  await page.mouse.click(field.x, field.y)
  await page.waitForTimeout(600)
  await expect(studioFrame(page).locator('.form-edit-input')).toHaveCount(0)
  expect(
    (await textFocus(page)).filter((focus) => focus.takesText),
    'focus on a form field',
  ).toEqual([])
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
      expect(cell).toMatch(entry === 'the keyboard alone' ? /^A1$/ : CELL)
      await page.keyboard.press('ArrowDown')
      await expect(nameBox(app), 'cell after a move down').toHaveValue(below(cell))
      const copied = await recordCopies(frame)
      await selectAllAndCopy(page)
      expect((await copied()).trim()).toBe(XLSX_VALUE)
      expect((await textFocus(page)).filter((focus) => focus.takesText)).toEqual([])
    })

    test(`hwpx opened for viewing moves and copies with the keys after ${entry}`, async ({
      page,
    }) => {
      await open(page, HWPX_PAGES, false, HWPX_READING)
      const studio = studioFrame(page)
      // on the text of the first page, above its figure
      const point = await documentPoint(page, 'hwpx', 0.25)
      // a Tab into the editor lands on its page area
      await enter(page, entry, point, () => studio.locator('#scroll-container').focus())
      const scrolled = () =>
        studio.evaluate(() => document.getElementById('scroll-container')!.scrollTop)
      const top = await scrolled()
      await page.keyboard.press('PageDown')
      await expect.poll(scrolled, { message: 'page after a page down' }).toBeGreaterThan(top)
      const copied = await recordCopies(studio)
      await selectAllAndCopy(page)
      expect(await copied()).toContain(HWPX_PAGES_TEXT)
      expect((await textFocus(page)).filter((focus) => focus.takesText)).toEqual([])
    })
  }

  test('xlsx opened for viewing extends a selection with the first key', async ({ page }) => {
    const app = await open(page, XLSX, false, XLSX_READING)
    const frame = appFrames(page)[0]!
    await frame.evaluate(() => {
      window.focus()
      ;(document.activeElement as HTMLElement | null)?.blur()
    })
    await page.keyboard.press('Shift+ArrowRight')
    await expect(nameBox(app)).toHaveValue('A1:B1')
    const copied = await recordCopies(frame)
    await page.keyboard.press(`${MODIFIER}+c`)
    expect((await copied()).split('\t')[0]).toBe(XLSX_VALUE)
  })

  test('hwpx opened for viewing selects with the first key after a Tab into it', async ({
    page,
  }) => {
    await open(page, HWPX, false, HWPX_READING)
    const studio = studioFrame(page)
    const onPageArea = () =>
      studio.evaluate(
        () => document.hasFocus() && document.activeElement?.id === 'scroll-container',
      )
    let tabs = 0
    while (!(await onPageArea())) {
      expect(++tabs, 'Tabs to reach the page area').toBeLessThan(80)
      await page.keyboard.press('Tab')
    }
    const copied = await recordCopies(studio)
    await page.keyboard.press(`${MODIFIER}+Shift+ArrowRight`)
    await page.keyboard.press(`${MODIFIER}+c`)
    // a Mac selects to the end of the line, other systems to the next word
    if (MAC) expect(await copied()).toBe(HWPX_FIRST_LINE)
    else expect((await copied()).trim()).toBe(HWPX_FIRST_LINE.split(' ')[0])
    expect((await textFocus(page)).filter((focus) => focus.takesText)).toEqual([])
  })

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

test('hwpx opened to edit takes a value typed into a tapped form field', async ({ page }) => {
  await open(page, formsSample(), true, HWPX_READING)
  const field = await formField(page)
  await page.touchscreen.tap(field.x, field.y)
  const input = studioFrame(page).locator('.form-edit-input')
  await expect(input).toBeFocused()
  await expect(input).toHaveValue(/FIRST/)
  await page.keyboard.type('SEUTAP')
  await page.keyboard.press('Enter')
  await expect(input).toHaveCount(0)
  await unsaved(page)
})
