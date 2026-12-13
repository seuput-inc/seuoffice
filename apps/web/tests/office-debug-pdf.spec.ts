import { readFileSync } from 'node:fs'
import { expect, test, type Locator, type Page } from '@playwright/test'
import { PDFDocument } from 'pdf-lib'

const line = 'Select and copy this line'

async function open(page: Page) {
  const pdf = await PDFDocument.create()
  const first = pdf.addPage([595, 842])
  first.drawText(line, { x: 72, y: 780, size: 16 })
  pdf.getForm().createTextField('name').addToPage(first, { x: 72, y: 700, width: 220, height: 28 })
  pdf.addPage([595, 842]).drawText('Second page', { x: 72, y: 780 })
  await page.addInitScript(() => {
    const keys: Record<string, string> = {
      KeyF: 'ㄹ',
      KeyS: 'ㄴ',
      KeyC: 'ㅊ',
      KeyZ: 'ㅋ',
      KeyY: 'ㅛ',
    }
    window.addEventListener(
      'keydown',
      (event) => {
        if ((event.metaKey || event.ctrlKey) && keys[event.code]) {
          Object.defineProperties(event, {
            key: { value: keys[event.code] },
            keyCode: { value: 229 },
          })
        }
      },
      true,
    )
  })
  await page.goto('/')
  await page.locator('#edit').check()
  await page.setInputFiles('#file', {
    name: 'keyboard.pdf',
    mimeType: 'application/pdf',
    buffer: Buffer.from(await pdf.save()),
  })
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.getByText(line).first()).toBeVisible({ timeout: 30_000 })
  return frame
}

async function compose(page: Page, field: Locator) {
  await field.focus()
  const ime = await page.context().newCDPSession(page)
  try {
    for (const parts of [
      ['ㅎ', '하', '한'],
      ['ㄱ', '그', '글'],
    ]) {
      for (const text of parts)
        await ime.send('Input.imeSetComposition', { text, selectionStart: 1, selectionEnd: 1 })
      await field.evaluate((el) => {
        for (const key of ['Escape', 'Tab', 'Backspace', 'Enter']) {
          const event = new KeyboardEvent('keydown', {
            key,
            code: key,
            ctrlKey: key === 'Enter',
            isComposing: true,
            bubbles: true,
            cancelable: true,
          })
          if (!el.dispatchEvent(event)) throw Error('Canceled IME key ' + key)
        }
      })
      await expect(field).toBeFocused()
      await ime.send('Input.insertText', { text: parts[2]! })
    }
    await expect(field).toHaveValue('한글')
  } finally {
    await ime.detach()
  }
}

test('PDF preserves Hangul in form fields, search and notes', async ({ page }, testInfo) => {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  const frame = await open(page)
  await compose(page, frame.locator('.pdf-form-input').first())
  await page.keyboard.press('Control+f')
  const search = frame.locator('.pdf-search-input')
  await expect(search).toBeFocused()
  await compose(page, search)
  await page.keyboard.press('Escape')
  await expect(search).toHaveCount(0)
  await frame.locator('.ribbon-tab', { hasText: '주석' }).first().click()
  await frame.getByRole('button', { name: '메모', exact: true }).click()
  const box = (await frame.locator('.pdf-draw-layer').first().boundingBox())!
  await page.mouse.click(box.x + box.width * 0.35, box.y + box.height * 0.3)
  const draft = frame.locator('.pdf-note-draft-box textarea')
  await compose(page, draft)
  await page.keyboard.press('Control+Enter')
  await expect(draft).toHaveCount(0)
  await expect(frame.locator('.pdf-note-card').first()).toContainText('한글')
  await page.screenshot({ path: testInfo.outputPath('office-debug-pdf.png') })
  expect(errors).toEqual([])
})

test('PDF copies selected text and saves a rotation after undo and redo', async ({
  page,
  context,
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  const frame = await open(page)
  const text = frame.locator('.textLayer span').filter({ hasText: line }).first()
  await text.click()
  await text.selectText()
  await page.keyboard.press('Control+c')
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain(line)
  const thumbs = frame.locator('.pdf-thumb')
  await thumbs.nth(1).click()
  await expect(thumbs.nth(1)).toHaveClass(/pdf-thumb-active/)
  await thumbs.first().click()
  await expect(thumbs.first()).toHaveClass(/pdf-thumb-active/)
  await frame.locator('.ribbon-tab', { hasText: '페이지' }).click()
  for (const name of ['페이지 가져오기', 'PDF 병합', '파일 크기 줄이기']) {
    await expect(frame.getByRole('button', { name, exact: true })).toBeDisabled()
  }
  await thumbs.first().locator('.pdf-thumb-box').click({ button: 'right' })
  await expect(frame.locator('.thumb-menu button').filter({ hasText: '복사' })).toBeDisabled()
  await page.keyboard.press('Escape')
  await frame.getByRole('button', { name: '오른쪽으로 회전' }).click()
  await expect(page.locator('#status')).toContainText('저장 안 함')
  await page.keyboard.press('Control+z')
  await expect(page.locator('#status')).not.toContainText('저장 안 함')
  await page.keyboard.press('Control+y')
  await expect(page.locator('#status')).toContainText('저장 안 함')
  const download = page.waitForEvent('download')
  await page.keyboard.press('Control+s')
  const saved = await PDFDocument.load(readFileSync(await (await download).path()))
  expect(saved.getPages().map((p) => p.getRotation().angle)).toEqual([90, 0])
  expect(errors).toEqual([])
})
