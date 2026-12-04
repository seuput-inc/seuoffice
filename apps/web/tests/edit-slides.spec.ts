import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { getSlideNotes, openPptx, type OpenedPptx, type SlideElement } from '@seuoffice/pptx-engine'
import {
  expect,
  test,
  type Download,
  type Frame,
  type FrameLocator,
  type Page,
} from '@playwright/test'

/**
 * The edits people make most after typing, on a page the host lets edit: duplicating slides,
 * dragging them into a new order and moving a shape, each kept by a save. What the page leaves to
 * the desktop app says so, and never surfaces as an uncaught error.
 */

/** What these tests read of the renderer's slides (pptx-render RenderSlide) */
interface ShownSlide {
  widthPx: number
  nodes: Array<{
    box: { centerX: number; centerY: number }
    text?: { lines: Array<{ runs: Array<{ text: string }> }> }
  }>
}

type SlidesPage = Window & { slidesApi: { getRenderSlides(): Promise<ShownSlide[] | null> } }

const repo = fileURLToPath(new URL('../../..', import.meta.url))
const FIXTURE = resolve(repo, 'packages/pptx-engine/tests/fixtures/01_standard_business.pptx')
const FILE_NAME = '01_standard_business.pptx'
/** The first text of each fixture slide, the way the tests tell the slides apart */
const FIRST_TEXTS = ['Q3 Business Review', 'Agenda', '', 'Revenue by Region', 'Thank you']
const DESKTOP_ONLY = '이 기능은 웹에서 아직 지원하지 않습니다. 데스크톱 앱에서 사용할 수 있습니다.'

/** Uncaught errors of the page and its app frame, for every test */
let pageErrors: string[] = []

async function open(page: Page): Promise<FrameLocator> {
  pageErrors = []
  page.on('pageerror', (error) => pageErrors.push(error.message))
  await page.goto('/')
  await page.setChecked('#edit', true)
  await page.setInputFiles('#file', FIXTURE)
  await expect(page.locator('#status')).toHaveText(FILE_NAME, { timeout: 30_000 })
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.locator('.thumb')).toHaveCount(5)
  return frame
}

test.afterEach(() => {
  expect(pageErrors).toEqual([])
})

const appFrame = (page: Page): Frame =>
  page.frames().find((candidate) => candidate !== page.mainFrame())!

const textsOf = (elements: SlideElement[]): string[] =>
  elements.flatMap((el) =>
    el.type === 'group'
      ? textsOf(el.children)
      : 'text' in el && el.text
        ? [el.text.paragraphs.map((p) => p.runs.map((r) => r.text).join('')).join('\n')]
        : [],
  )

async function reopen(download: Download): Promise<OpenedPptx> {
  return openPptx(new Uint8Array(readFileSync(await download.path())))
}

const firstTexts = (opened: OpenedPptx): string[] =>
  opened.deck.slides.map((slide) => textsOf(slide.elements)[0] ?? '')

/** The first text of every slide as the renderer draws the deck now */
async function shownFirstTexts(page: Page): Promise<string[]> {
  return appFrame(page).evaluate(async () => {
    const slides = await (window as unknown as SlidesPage).slidesApi.getRenderSlides()
    return (slides ?? []).map((slide) => {
      const node = slide.nodes.find((candidate) => candidate.text)
      return (
        node?.text?.lines.map((line) => line.runs.map((run) => run.text).join('')).join('') ?? ''
      )
    })
  })
}

async function saveByHost(page: Page): Promise<OpenedPptx> {
  const saved = page.waitForEvent('download')
  await page.click('#save')
  return reopen(await saved)
}

test('duplicates slides from the thumbnail menu and with Ctrl+D, and saves the copies', async ({
  page,
}) => {
  const frame = await open(page)

  await frame.locator('.thumb').nth(1).click({ button: 'right' })
  await frame.locator('.ctx-menu').getByText('슬라이드 복제', { exact: true }).click()
  await expect(frame.locator('.thumb')).toHaveCount(6)
  await expect(page.locator('#status')).toContainText('저장 안 함')

  // the copy is selected in the slide list, which keeps the focus: Ctrl+D copies it again
  await frame.locator('.thumb').nth(2).click()
  await page.keyboard.press('ControlOrMeta+D')
  await expect(frame.locator('.thumb')).toHaveCount(7)
  await page.keyboard.press('ControlOrMeta+Z')
  await expect(frame.locator('.thumb')).toHaveCount(6)

  const twice = ['Q3 Business Review', 'Agenda', 'Agenda', '', 'Revenue by Region', 'Thank you']
  expect(await shownFirstTexts(page)).toEqual(twice)
  expect(firstTexts(await saveByHost(page))).toEqual(twice)
  await expect(page.locator('#status')).toHaveText(FILE_NAME)
})

const notesOf = (opened: OpenedPptx): string[] =>
  opened.deck.slides.map((slide) => getSlideNotes(opened.archive, slide.path))

/** Write the speaker notes of the slide at `index`, committed by going to the first slide */
async function writeNotes(frame: FrameLocator, page: Page, index: number, text: string) {
  await frame.locator('.thumb').nth(index).click()
  await frame.locator('.notes-pane textarea').click()
  await page.keyboard.press('ControlOrMeta+A')
  await page.keyboard.type(text)
  await frame.locator('.thumb').first().click()
}

test('a duplicated slide keeps its speaker notes, and they are its own', async ({ page }) => {
  const frame = await open(page)
  await writeNotes(frame, page, 1, 'Walk through the agenda')

  await frame.locator('.thumb').nth(1).click({ button: 'right' })
  await frame.locator('.ctx-menu').getByText('슬라이드 복제', { exact: true }).click()
  await expect(frame.locator('.thumb')).toHaveCount(6)
  expect(notesOf(await saveByHost(page)).slice(1, 3)).toEqual([
    'Walk through the agenda',
    'Walk through the agenda',
  ])

  // the copy's notes change on their own
  await writeNotes(frame, page, 2, 'Second pass')
  expect(notesOf(await saveByHost(page)).slice(1, 3)).toEqual([
    'Walk through the agenda',
    'Second pass',
  ])
})

test('drags a thumbnail into a new place and saves the order', async ({ page }) => {
  const frame = await open(page)
  const last = frame.locator('.thumb').nth(4)
  const first = frame.locator('.thumb').nth(0)
  // dropped on the top half of the first thumbnail: before it
  await last.dragTo(first, { targetPosition: { x: 20, y: 4 } })
  const moved = ['Thank you', 'Q3 Business Review', 'Agenda', '', 'Revenue by Region']
  await expect.poll(() => shownFirstTexts(page)).toEqual(moved)

  await page.keyboard.press('ControlOrMeta+Z')
  await expect.poll(() => shownFirstTexts(page)).toEqual(FIRST_TEXTS)
  await page.keyboard.press('ControlOrMeta+Shift+Z')
  await expect.poll(() => shownFirstTexts(page)).toEqual(moved)

  expect(firstTexts(await saveByHost(page))).toEqual(moved)
})

test('moves a shape on the slide and keeps it there through a save', async ({ page }) => {
  await open(page)
  const before = await openPptx(new Uint8Array(readFileSync(FIXTURE)))
  const title = before.deck.slides[0]!.elements.find((el) =>
    textsOf([el]).includes('Q3 Business Review'),
  )!

  // the title's center on screen, and how many screen pixels one drawn pixel is
  const at = await appFrame(page).evaluate(async (wanted) => {
    const stage = document.querySelector('.stage-rel')!.getBoundingClientRect()
    const slides = await (window as unknown as SlidesPage).slidesApi.getRenderSlides()
    const slide = slides![0]!
    const node = slide.nodes.find(
      (candidate) =>
        candidate.text?.lines.map((line) => line.runs.map((run) => run.text).join('')).join('') ===
        wanted,
    )!
    const k = stage.width / slide.widthPx
    return { x: stage.x + node.box.centerX * k, y: stage.y + node.box.centerY * k, k }
  }, 'Q3 Business Review')
  const viewer = (await page.locator('#viewer iframe').boundingBox())!
  const start = { x: viewer.x + at.x, y: viewer.y + at.y }

  await page.mouse.move(start.x, start.y)
  await page.mouse.down()
  for (let step = 1; step <= 10; step++)
    await page.mouse.move(start.x + step * 8, start.y + step * 6)
  await page.mouse.up()
  await expect(page.locator('#status')).toContainText('저장 안 함')

  const saved = await saveByHost(page)
  const moved = saved.deck.slides[0]!.elements.find((el) =>
    textsOf([el]).includes('Q3 Business Review'),
  )!
  const dx = moved.transform.offset.x - title.transform.offset.x
  const dy = moved.transform.offset.y - title.transform.offset.y
  // 80 by 60 screen pixels, in the deck's EMU (snapping may shift it a little)
  const emuPerScreenPx = before.deck.size.cx / (await shownWidthPx(page)) / at.k
  expect(Math.abs(dx - 80 * emuPerScreenPx)).toBeLessThan(12 * emuPerScreenPx)
  expect(Math.abs(dy - 60 * emuPerScreenPx)).toBeLessThan(12 * emuPerScreenPx)
  expect(moved.transform.offset.cx).toBe(title.transform.offset.cx)
  expect(moved.transform.offset.cy).toBe(title.transform.offset.cy)
})

async function shownWidthPx(page: Page): Promise<number> {
  return appFrame(page).evaluate(async () => {
    const slides = await (window as unknown as SlidesPage).slidesApi.getRenderSlides()
    return slides![0]!.widthPx
  })
}

test('what only the desktop app does is marked, and trying it says so without an error', async ({
  page,
}) => {
  const frame = await open(page)
  const toast = frame.locator('.app-toast')

  // the Insert tab marks the commands the page leaves to the desktop app
  await frame.locator('.ribbon').getByText('삽입', { exact: true }).click()
  const table = frame.locator('.rb-big[data-web-off]', { hasText: '표' }).first()
  await expect(table).toHaveAttribute('aria-disabled', 'true')
  await expect(table).toHaveAttribute('data-tip', '데스크톱 앱에서 사용할 수 있습니다')
  // a person can still press it (aria-disabled, not disabled): it explains instead of opening
  await table.click({ force: true })
  await expect(toast).toContainText(DESKTOP_ONLY)
  // the table picker stays closed
  await expect(frame.locator('.rb-table-picker')).toHaveCount(0)

  // a command that is not marked asks the bridge, which refuses with the same notice
  await expect(toast).toHaveCount(0, { timeout: 10_000 })
  await frame.locator('.thumb').nth(1).click({ button: 'right' })
  await frame.locator('.ctx-menu').getByText('슬라이드 숨기기', { exact: true }).click()
  await expect(toast).toContainText(DESKTOP_ONLY)

  // nothing changed, and nothing reached the page as an uncaught error (afterEach)
  await expect(page.locator('#status')).toHaveText(FILE_NAME)
  expect(await shownFirstTexts(page)).toEqual(FIRST_TEXTS)
})
