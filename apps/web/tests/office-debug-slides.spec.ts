import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { openPptx } from '@seuoffice/pptx-engine'

interface ShownSlide {
  widthPx: number
  nodes: Array<{
    box: { centerX: number; centerY: number }
    text?: { lines: Array<{ runs: Array<{ text: string }> }> }
  }>
}

const fixture = fileURLToPath(
  new URL(
    '../../../packages/pptx-engine/tests/fixtures/01_standard_business.pptx',
    import.meta.url,
  ),
)

async function open(page: Page) {
  await page.goto('/')
  await page.locator('#edit').check()
  await page.setInputFiles('#file', fixture)
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.locator('.thumb')).toHaveCount(5, { timeout: 30_000 })
  return frame
}

async function chord(frame: FrameLocator, code: string, key: string, shiftKey = false) {
  const handled = await frame.locator('body').evaluate(
    (_, init) =>
      !document.activeElement!.dispatchEvent(
        new KeyboardEvent('keydown', {
          ...init,
          ctrlKey: !/mac/i.test(navigator.platform),
          metaKey: /mac/i.test(navigator.platform),
          bubbles: true,
          cancelable: true,
        }),
      ),
    { code, key, shiftKey },
  )
  expect(handled, code).toBe(true)
}

test('PPTX starts Hangul directly on a shape and saves the composed text once', async ({
  page,
}, testInfo) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  const frame = await open(page)
  const stage = frame.locator('.stage-rel')
  const at = await stage.evaluate(async (el) => {
    const api = (window as unknown as { slidesApi: { getRenderSlides(): Promise<ShownSlide[]> } })
      .slidesApi
    const [slide] = await api.getRenderSlides()
    const subtitle = slide.nodes.find((n) =>
      n.text?.lines.some((l) =>
        l.runs
          .map((r) => r.text)
          .join('')
          .includes('Fiscal Year 2026'),
      ),
    )!
    const scale = el.getBoundingClientRect().width / slide.widthPx
    return { x: subtitle.box.centerX * scale, y: subtitle.box.centerY * scale }
  })
  const bounds = (await stage.boundingBox())!
  await page.mouse.click(bounds.x + at.x, bounds.y + at.y)
  await expect
    .poll(() =>
      stage.evaluate(() => {
        const control = (
          window as unknown as {
            __seuofficeControl(req: { cmd: 'selection' }): { result: { elements: string[] } }
          }
        ).__seuofficeControl
        return control({ cmd: 'selection' }).result.elements.length
      }),
    )
    .toBe(1)
  await frame.locator('body').evaluate((el) => {
    const start = new KeyboardEvent('keydown', {
      key: 'Process',
      code: 'KeyG',
      keyCode: 229,
      bubbles: true,
      cancelable: true,
    })
    if (!el.dispatchEvent(start)) throw new Error('IME start was canceled')
  })
  const editor = frame.locator('.slide-text-editor')
  await expect(editor).toBeFocused()
  const ime = await page.context().newCDPSession(page)
  try {
    for (const parts of [
      ['ㅎ', '하', '한'],
      ['ㄱ', '그', '글'],
    ]) {
      for (const text of parts)
        await ime.send('Input.imeSetComposition', { text, selectionStart: 1, selectionEnd: 1 })
      await editor.evaluate((el) => {
        for (const key of ['Enter', 'Tab', 'Backspace', 'Escape']) {
          const e = new KeyboardEvent('keydown', {
            key,
            code: key,
            isComposing: true,
            bubbles: true,
            cancelable: true,
          })
          if (!el.dispatchEvent(e)) throw new Error('IME key canceled: ' + key)
        }
      })
      await ime.send('Input.insertText', { text: parts[2] })
    }
  } finally {
    await ime.detach()
  }
  await expect(editor).toHaveText('한글')
  await chord(frame, 'KeyA', 'ㅁ')
  await chord(frame, 'KeyU', 'ㅕ')
  await chord(frame, 'KeyF', 'ㄹ')
  const query = frame.locator('.find-panel input').first()
  await expect(query).toBeFocused()
  await query.fill('한글')
  await query.evaluate((input) => {
    for (const key of ['Enter', 'Escape'])
      input.dispatchEvent(new KeyboardEvent('keydown', { key, isComposing: true, bubbles: true }))
  })
  await expect(query).toBeFocused()
  await expect(page.locator('#status')).toContainText('저장 안 함')
  await page.screenshot({ path: testInfo.outputPath('office-debug-slides.png') })
  const download = page.waitForEvent('download')
  await chord(frame, 'KeyS', 'ㄴ')
  const reopened = await openPptx(new Uint8Array(readFileSync(await (await download).path())))
  const runs = reopened.deck.slides[0].elements.flatMap((el) =>
    'text' in el && el.text ? el.text.paragraphs.flatMap((p) => p.runs) : [],
  )
  expect(runs.map((run) => run.text).join('')).toBe('Q3 Business Review한글')
  expect(runs.at(-1)?.underline).toBe(true)
  expect(errors).toEqual([])
})

test('PPTX Korean slide rail shortcuts add, duplicate, undo, redo and keep the final slide', async ({
  page,
}) => {
  const frame = await open(page)
  const slides = frame.locator('.thumb')
  await slides.nth(1).click()
  const mac = await frame.locator('body').evaluate(() => /mac/i.test(navigator.platform))
  if (mac) await chord(frame, 'KeyN', 'ㅜ', true)
  else await chord(frame, 'KeyM', 'ㅡ')
  await expect(slides).toHaveCount(6)
  await chord(frame, 'KeyZ', 'ㅋ')
  await expect(slides).toHaveCount(5)
  await slides.nth(1).click()
  await chord(frame, 'KeyD', 'ㅇ')
  await expect(slides).toHaveCount(6)
  await chord(frame, 'KeyZ', 'ㅋ')
  await expect(slides).toHaveCount(5)
  await chord(frame, 'KeyY', 'ㅛ')
  await expect(slides).toHaveCount(6)
  await slides.first().click()
  await chord(frame, 'KeyA', 'ㅁ')
  await expect(frame.locator('.thumb[aria-selected="true"]')).toHaveCount(6)
  await page.keyboard.press('Delete')
  await expect(slides).toHaveCount(1)
  await slides.first().click()
  await page.keyboard.press('Backspace')
  const download = page.waitForEvent('download')
  await chord(frame, 'KeyS', 'ㄴ')
  const reopened = await openPptx(new Uint8Array(readFileSync(await (await download).path())))
  expect(reopened.deck.slides).toHaveLength(1)
})
