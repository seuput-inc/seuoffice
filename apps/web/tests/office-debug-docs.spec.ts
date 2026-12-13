import { readFile } from 'node:fs/promises'
import { expect, test, type Locator, type Page } from '@playwright/test'
import { buildDocx } from '../../../packages/docx-engine/tests/helpers/build-docx'

async function open(page: Page, buffer: Buffer) {
  await page.goto('/')
  await page.locator('#edit').check()
  await page.setInputFiles('#file', {
    name: 'keyboard.docx',
    mimeType: 'application/octet-stream',
    buffer,
  })
  await expect(page.locator('#status')).toContainText('keyboard.docx', { timeout: 30_000 })
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.locator('.ProseMirror[contenteditable=true]')).toBeVisible({ timeout: 30_000 })
  return frame
}

async function chord(target: Locator, code: string, key: string) {
  const handled = await target.evaluate(
    (el, init) =>
      !el.dispatchEvent(
        new KeyboardEvent('keydown', {
          ...init,
          ctrlKey: true,
          bubbles: true,
          cancelable: true,
        }),
      ),
    { code, key },
  )
  expect(handled, code).toBe(true)
}

async function imeKeys(target: Locator) {
  await target.evaluate((el) => {
    for (const key of ['Tab', 'Backspace', 'Enter', 'Escape']) {
      for (const init of [{ isComposing: true }, { keyCode: 229 }]) {
        const event = new KeyboardEvent('keydown', {
          key,
          code: key,
          bubbles: true,
          cancelable: true,
          ...init,
        })
        if (!el.dispatchEvent(event)) throw new Error('IME key canceled: ' + key)
      }
    }
  })
}

test('DOCX Korean IME, formatting, replace and save survive a reopen', async ({
  page,
}, testInfo) => {
  const para = (text: string) => '<w:p><w:r><w:t>' + text + '</w:t></w:r></w:p>'
  const source = await buildDocx({
    bodyXml:
      para('본문') +
      '<w:tbl><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>' +
      '<w:tr><w:tc>' +
      para('표') +
      '</w:tc><w:tc>' +
      para('다음 칸') +
      '</w:tc></w:tr></w:tbl>' +
      para('원문'),
  })
  const frame = await open(page, Buffer.from(source))
  const editor = frame.locator('.ProseMirror')
  const ime = await page.context().newCDPSession(page)
  try {
    for (const start of ['본문', '표']) {
      await editor.getByText(start, { exact: true }).first().click()
      await page.keyboard.press('End')
      for (const syllable of [
        ['ㅎ', '하', '한'],
        ['ㄱ', '그', '글'],
      ]) {
        for (const text of syllable) {
          await ime.send('Input.imeSetComposition', { text, selectionStart: 1, selectionEnd: 1 })
        }
        await imeKeys(editor)
        await ime.send('Input.insertText', { text: syllable[2] })
      }
      await expect(editor).toContainText(start + '한글')
    }
  } finally {
    await ime.detach()
  }

  await page.keyboard.press('Shift+ArrowLeft')
  await page.keyboard.press('Shift+ArrowLeft')
  await chord(editor, 'KeyB', 'ㅠ')
  await expect(editor.locator('td strong')).toHaveText('한글')
  await chord(editor, 'KeyZ', 'ㅋ')
  await expect(editor.locator('td strong')).toHaveCount(0)
  await chord(editor, 'KeyY', 'ㅛ')
  await expect(editor.locator('td strong')).toHaveText('한글')
  await chord(editor, 'KeyI', 'ㅑ')
  await chord(editor, 'KeyU', 'ㅕ')
  await chord(editor, 'KeyF', 'ㄹ')
  const query = frame.locator('.find-input').first()
  await expect(query).toBeFocused()
  await query.fill('원문')
  await chord(query, 'KeyH', 'ㅗ')
  const replacement = frame.locator('.find-input').nth(1)
  await expect(replacement).toBeFocused()
  await replacement.fill('바꾼 글')
  await imeKeys(replacement)
  await expect(replacement).toBeFocused()
  await expect(editor).toContainText('원문')
  await replacement.press('Enter')
  await expect(editor).toContainText('바꾼 글')
  await page.screenshot({ path: testInfo.outputPath('office-debug-docs.png') })

  const download = page.waitForEvent('download')
  await chord(replacement, 'KeyS', 'ㄴ')
  const reopened = await open(page, await readFile(await (await download).path()))
  const saved = reopened.locator('.ProseMirror')
  for (const tag of ['strong', 'em', 'u'])
    await expect(saved.locator('td ' + tag)).toHaveText('한글')
  await expect(saved.locator('td').first()).toHaveText('표한글')
  await expect(saved).toContainText('본문한글')
  await expect(saved).toContainText('바꾼 글')
})

test('DOCX ribbon and last-cell Tab insert formatted rows and columns', async ({ page }) => {
  const cell = (text: string) =>
    '<w:tc><w:tcPr><w:shd w:fill="FFDDAA"/></w:tcPr>' +
    '<w:p><w:r><w:t>' +
    text +
    '</w:t></w:r></w:p></w:tc>'
  const source = await buildDocx({
    bodyXml:
      '<w:p/><w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/></w:tblPr>' +
      '<w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/></w:tblGrid>' +
      '<w:tr><w:trPr><w:trHeight w:val="500"/></w:trPr>' +
      cell('가') +
      cell('나') +
      '</w:tr></w:tbl><w:p/>',
  })
  const frame = await open(page, Buffer.from(source))
  const rows = frame.locator('.ProseMirror table.doc-table tr')
  const columns = rows.first().locator('td')
  const layout = frame.locator('.ribbon-tab', { hasText: '테이블 레이아웃' })
  const action = (name: string) =>
    frame.locator('.table-ribbon-body').getByRole('button', { name, exact: true })
  await columns.last().click()
  await layout.click()
  await action('오른쪽에 삽입').click()
  await expect(columns).toHaveCount(3)
  await expect(columns.last()).toHaveCSS('background-color', 'rgb(255, 221, 170)')
  await action('아래에 삽입').click()
  await expect(rows).toHaveCount(2)
  await expect(rows.last().locator('td').first()).toHaveCSS(
    'background-color',
    'rgb(255, 221, 170)',
  )

  await rows.last().locator('td').first().click()
  await action('삭제').click()
  await frame.locator('.layout-menu button', { hasText: '행 삭제' }).click()
  await expect(rows).toHaveCount(1)
  await columns.last().click()
  await layout.click()
  await action('삭제').click()
  await frame.locator('.layout-menu button', { hasText: '열 삭제' }).click()
  await expect(columns).toHaveText(['가', '나'])
  // Deleting the active column can leave the cursor in the paragraph below
  // the table. Click the text, not the padding of the resized cell.
  const last = columns.last().locator('p')
  await last.click()
  await expect(layout).toBeVisible()
  await expect
    .poll(() => last.evaluate((p) => p.contains(getSelection()?.anchorNode ?? null)))
    .toBe(true)
  await page.keyboard.press('Tab')
  await expect(rows).toHaveCount(2)
  await expect(rows.last().locator('td').last()).toHaveCSS('background-color', 'rgb(255, 221, 170)')
})

test('DOCX selection, native clipboard and paragraph breaks work with Korean keys', async ({
  page,
  context,
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const source = await buildDocx({ bodyXml: '<w:p><w:r><w:t>한글</w:t></w:r></w:p>' })
  const frame = await open(page, Buffer.from(source))
  const editor = frame.locator('.ProseMirror')
  const first = editor.locator('p').first()
  await expect(first).toHaveText('한글')
  await first.click()
  // Keep native clipboard actions while exposing the Korean layout to the editor.
  await editor.evaluate((el) => {
    const keys: Record<string, string> = { KeyC: 'ㅊ', KeyX: 'ㅌ', KeyV: 'ㅍ' }
    el.addEventListener(
      'keydown',
      (event) => {
        const { code } = event as KeyboardEvent
        if (keys[code]) Object.defineProperty(event, 'key', { value: keys[code] })
      },
      true,
    )
  })
  await chord(editor, 'KeyA', 'ㅁ')
  await page.keyboard.press('ControlOrMeta+c')
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain('한글')
  // Collapsing an all-document selection with an arrow depends on its
  // direction. Start the new paragraph explicitly at the end of the text.
  await first.click()
  await page.keyboard.press('End')
  await expect
    .poll(() =>
      first.evaluate((p) => {
        const selection = getSelection()
        if (!selection?.isCollapsed || !p.contains(selection.anchorNode)) return ''
        const range = selection.getRangeAt(0).cloneRange()
        range.setStart(p, 0)
        return range.toString()
      }),
    )
    .toBe('한글')
  await page.keyboard.press('Enter')
  await expect(editor.locator('p')).toHaveText(['한글', ''])
  await page.keyboard.press('ControlOrMeta+v')
  await expect(editor.locator('p')).toHaveText(['한글', '한글'])
  await page.keyboard.press('Shift+Home')
  await page.keyboard.press('ControlOrMeta+x')
  await expect(editor.locator('p')).toHaveText(['한글', ''])
  await page.keyboard.press('Backspace')
  await expect(editor.locator('p')).toHaveText(['한글'])
})

test('DOCX Replace preserves selected text under the Mac keymap', async ({ page }) => {
  await page.addInitScript(() =>
    Object.defineProperty(navigator, 'platform', { value: 'MacIntel' }),
  )
  const source = await buildDocx({ bodyXml: '<w:p><w:r><w:t>원문</w:t></w:r></w:p>' })
  const frame = await open(page, Buffer.from(source))
  const editor = frame.locator('.ProseMirror')
  await editor.getByText('원문', { exact: true }).first().click()
  await chord(editor, 'KeyA', 'ㅁ')
  await editor.dispatchEvent('keydown', {
    key: 'ㅗ',
    code: 'KeyH',
    keyCode: 72,
    ctrlKey: true,
    bubbles: true,
    cancelable: true,
  })
  await expect(frame.locator('.find-input').nth(1)).toBeFocused()
  await expect(editor).toHaveText('원문')
})
