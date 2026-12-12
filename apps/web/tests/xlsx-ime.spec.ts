import { readFileSync } from 'node:fs'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'

const fixture = new URL('../../sheets/fixtures/generated/compatibility-edit.xlsx', import.meta.url)

async function open(page: Page, buffer = readFileSync(fixture)) {
  await page.goto('/')
  await page.locator('#edit').check()
  await page.setInputFiles('#file', {
    name: 'ime.xlsx',
    mimeType: 'application/octet-stream',
    buffer,
  })
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.locator('footer.status-bar')).toContainText('모두 로드', { timeout: 30_000 })
  return frame
}

function editors(frame: FrameLocator) {
  return frame
    .locator('body')
    .evaluate(() =>
      (
        window as unknown as { __seuofficeDebug: { editorText(): string[] } }
      ).__seuofficeDebug.editorText(),
    )
}

async function select(frame: FrameLocator, address: string) {
  const box = frame.locator('input.univer-appearance-none').first()
  await expect(box).not.toHaveValue('')
  await box.fill(address.toLowerCase())
  await box.press('Enter')
  await box.blur()
  await expect(frame.locator('[id="__editor___INTERNAL_EDITOR__DOCS_NORMAL"]')).toBeFocused()
}

for (const throughFormulaBar of [false, true]) {
  test(`Korean composition from the ${throughFormulaBar ? 'formula bar' : 'cell'} survives one commit and reopen`, async ({
    page,
  }) => {
    await page.addInitScript(() => {
      Object.assign(window, { __seuofficeDebugHooks: true })
    })
    const frame = await open(page)
    await select(frame, 'D4')
    const key = throughFormulaBar ? 'Tab' : 'Enter'
    if (throughFormulaBar) {
      await frame.locator('[data-u-comp="formula-bar"] canvas').last().click()
      await expect(
        frame.locator('[id="__editor___INTERNAL_EDITOR__DOCS_FORMULA_BAR"]'),
      ).toBeFocused()
    }
    const ime = await page.context().newCDPSession(page)
    let committed = ''
    try {
      for (const syllable of [
        ['ㅎ', '하', '한'],
        ['ㄱ', '그', '글'],
      ]) {
        for (const text of syllable) {
          await ime.send('Input.imeSetComposition', {
            text,
            selectionStart: text.length,
            selectionEnd: text.length,
          })
          await expect.poll(() => editors(frame)).toEqual([committed + text, committed + text])
        }
        // The IME consumes this key. It must not also navigate the grid.
        await frame.locator('[data-u-comp="editor"]:focus').evaluate((element, key) => {
          element.dispatchEvent(
            new KeyboardEvent('keydown', {
              key,
              code: key,
              keyCode: key === 'Tab' ? 9 : 13,
              isComposing: true,
              bubbles: true,
              cancelable: true,
            }),
          )
        }, key)
        await expect(frame.locator('input.univer-appearance-none').first()).toHaveValue('D4')
        const text = syllable[2]!
        await ime.send('Input.insertText', { text })
        committed += text
        await expect.poll(() => editors(frame)).toEqual([committed, committed])
      }
    } finally {
      await ime.detach()
    }
    await page.keyboard.press(key)
    await expect(frame.locator('input.univer-appearance-none').first()).toHaveValue(
      throughFormulaBar ? 'E4' : 'D5',
    )
    await select(frame, 'D4')
    await expect.poll(() => editors(frame)).toEqual(['한글', '한글'])
    const download = page.waitForEvent('download')
    await page.locator('#save').click()
    const reopened = await open(page, readFileSync(await (await download).path()))
    await select(reopened, 'D4')
    await expect.poll(() => editors(reopened)).toEqual(['한글', '한글'])
  })
}
