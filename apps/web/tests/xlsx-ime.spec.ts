import { readFileSync } from 'node:fs'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { select } from './xlsx-grid'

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
      const compose = async (text: string) => {
        await ime.send('Input.imeSetComposition', {
          text,
          selectionStart: text.length,
          selectionEnd: text.length,
        })
        await expect.poll(() => editors(frame)).toEqual([committed + text, committed + text])
      }
      for (const syllable of [
        ['ㅎ', '하', '한'],
        ['ㄱ', '그', '글'],
      ]) {
        for (const text of syllable) await compose(text)
        // Candidate navigation, correction and confirmation are consumed by
        // the IME. Chromium reports either the named key or Process (229).
        await frame.locator('[data-u-comp="editor"]:focus').evaluate((element, key) => {
          for (const [code, keyCode] of [
            ['ArrowLeft', 37],
            ['ArrowUp', 38],
            ['ArrowRight', 39],
            ['ArrowDown', 40],
            ['Backspace', 8],
            ['Escape', 27],
            [key, key === 'Tab' ? 9 : 13],
          ] as const) {
            for (const isComposing of [true, false]) {
              const event = new KeyboardEvent('keydown', {
                key: isComposing ? code : 'Process',
                code,
                keyCode: isComposing ? keyCode : 229,
                isComposing,
                bubbles: true,
                cancelable: true,
              })
              if (!element.dispatchEvent(event)) throw new Error('IME key canceled: ' + code)
            }
          }
        }, key)
        await expect(frame.locator('input.univer-appearance-none').first()).toHaveValue('D4')
        const text = syllable[2]!
        await expect.poll(() => editors(frame)).toEqual([committed + text, committed + text])
        if (committed) {
          // The IME removes the last consonant, discards the unfinished
          // syllable and starts again without disturbing the first one.
          await compose('그')
          await compose('')
          for (const part of syllable) await compose(part)
        }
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
