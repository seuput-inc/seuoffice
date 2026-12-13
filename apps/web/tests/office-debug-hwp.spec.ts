import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'
import init, { HwpDocument } from '@rhwp/core'

test.beforeAll(async () => {
  const dir = dirname(createRequire(import.meta.url).resolve('@rhwp/core'))
  await init({ module_or_path: readFileSync(join(dir, 'rhwp_bg.wasm')) })
})

async function open(page: Page, edit: boolean) {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  const doc = HwpDocument.createEmpty()
  try {
    doc.createBlankDocument()
    doc.insertText(0, 0, 0, '문서 입력 ')
    const buffer = Buffer.from(edit ? doc.exportHwpx() : doc.exportHwp())
    await page.goto('/')
    await page.locator('#edit').setChecked(edit)
    await page.setInputFiles('#file', {
      name: edit ? '편집.hwpx' : '보기.hwp',
      mimeType: 'application/octet-stream',
      buffer,
    })
  } finally {
    doc.free()
  }
  const app = page.frameLocator('#viewer iframe')
  await expect(app.locator('.hwp-app[data-phase="ready"]')).toHaveCount(1, { timeout: 45_000 })
  const studio = app.frameLocator('.hwp-editor-host iframe')
  const input = studio.locator('textarea[aria-label="문서 편집 입력"]')
  await expect(input).toBeAttached()
  return { app, studio, input, errors }
}

async function shortcut(target: Locator, code: string, key: string, shiftKey = false) {
  const handled = await target.evaluate(
    (el, init) => {
      return !el.dispatchEvent(
        new KeyboardEvent('keydown', {
          ...init,
          ctrlKey: true,
          cancelable: true,
          bubbles: true,
        }),
      )
    },
    { key, code, shiftKey },
  )
  expect(handled, code).toBe(true)
}

test('HWP view mode selects, copies and finds from a Korean keyboard', async ({ page }) => {
  const { studio, input, errors } = await open(page, false)
  await shortcut(studio.locator('body'), 'KeyA', 'ㅁ')
  await expect(input).toBeFocused()
  await input.evaluate((el) => {
    window.addEventListener(
      'copy',
      (e) => {
        el.setAttribute('data-copy', e.clipboardData?.getData('text/plain') ?? '')
      },
      { once: true },
    )
  })
  await shortcut(input, 'KeyC', 'ㅊ')
  await expect(input).toHaveAttribute('data-copy', /문서 입력/)
  await shortcut(input, 'KeyF', 'ㄹ')
  const query = studio.locator('.find-dialog-input').first()
  await expect(query).toBeFocused()
  await query.fill('문서')
  await query.dispatchEvent('keydown', { key: 'Enter', keyCode: 229 })
  await query.dispatchEvent('keydown', { key: 'Escape', isComposing: true })
  await expect(query).toBeFocused()
  await query.press('Enter')
  await expect(studio.locator('.find-dialog-match-count')).toContainText('1')
  await query.press('Escape')
  await expect(query).toBeHidden()
  expect(errors).toEqual([])
})

test('HWPX composes Korean, undoes and redoes, formats and reopens the saved text', async ({
  page,
}, testInfo) => {
  const { app, input, errors } = await open(page, true)
  await input.focus()
  await expect(input).toBeFocused()
  await page.keyboard.press('End')
  const ime = await page.context().newCDPSession(page)
  try {
    for (const syllable of [
      ['ㅎ', '하', '한'],
      ['ㄱ', '그', '글'],
    ]) {
      for (const text of syllable) {
        await ime.send('Input.imeSetComposition', { text, selectionStart: 1, selectionEnd: 1 })
      }
      await input.dispatchEvent('keydown', { key: 'Enter', code: 'Enter', isComposing: true })
      await ime.send('Input.insertText', { text: syllable[2] })
    }
  } finally {
    await ime.detach()
  }
  await shortcut(input, 'KeyZ', 'ㅋ')
  await shortcut(input, 'KeyZ', 'ㅋ', true)
  await page.keyboard.press('Shift+ArrowLeft')
  await page.keyboard.press('Shift+ArrowLeft')
  await shortcut(input, 'KeyB', 'ㅠ')
  await shortcut(input, 'KeyI', 'ㅑ')
  await shortcut(input, 'KeyU', 'ㅕ')
  const download = page.waitForEvent('download')
  await shortcut(input, 'KeyS', 'ㄴ')
  const doc = new HwpDocument(readFileSync(await (await download).path()))
  try {
    expect(JSON.parse(doc.getTextFileText())).toBe('문서 입력 한글')
    expect(JSON.parse(doc.getCharPropertiesAt(0, 0, 7))).toMatchObject({
      bold: true,
      italic: true,
      underline: true,
    })
  } finally {
    doc.free()
  }
  await page.screenshot({ path: testInfo.outputPath('office-debug-hwp.png') })
  await app.locator('.memo-toggle').click()
  await app.locator('.memo-add-button').click()
  const memo = app.locator('.memo-textarea')
  await memo.fill('메모')
  await memo.dispatchEvent('keydown', { key: 'Escape', keyCode: 229 })
  await expect(memo).toBeFocused()
  await memo.press('Escape')
  await expect(memo).toBeHidden()
  expect(errors).toEqual([])
})

test('HWPX Ctrl+S waits for the composing syllable in the editor frame', async ({ page }) => {
  const { input, errors } = await open(page, true)
  await input.focus()
  await page.keyboard.press('End')
  const ime = await page.context().newCDPSession(page)
  const download = page.waitForEvent('download')
  try {
    for (const text of ['ㅎ', '하', '한']) {
      await ime.send('Input.imeSetComposition', { text, selectionStart: 1, selectionEnd: 1 })
    }
    await input.dispatchEvent('keydown', {
      code: 'KeyS',
      key: 'Process',
      ctrlKey: true,
      keyCode: 229,
      isComposing: true,
    })
    await ime.send('Input.insertText', { text: '한' })
  } finally {
    await ime.detach()
  }
  const doc = new HwpDocument(readFileSync(await (await download).path()))
  try {
    expect(JSON.parse(doc.getTextFileText())).toBe('문서 입력 한')
  } finally {
    doc.free()
  }
  expect(errors).toEqual([])
})
