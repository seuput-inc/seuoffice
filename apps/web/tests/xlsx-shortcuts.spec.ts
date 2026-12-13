import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { strFromU8, unzipSync } from 'fflate'
import { grid, select } from './xlsx-grid'

const fixture = fileURLToPath(
  new URL('../../sheets/fixtures/generated/compatibility-edit.xlsx', import.meta.url),
)

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    Object.assign(window, { __seuofficeDebugHooks: true })
    // Preserve trusted browser gestures (particularly paste). Only the
    // layout-dependent fields differ on a Korean keyboard outside composition.
    const letters: Record<string, string> = {
      KeyA: 'ㅁ',
      KeyB: 'ㅠ',
      KeyC: 'ㅊ',
      KeyD: 'ㅇ',
      KeyF: 'ㄹ',
      KeyH: 'ㅗ',
      KeyI: 'ㅑ',
      KeyR: 'ㄱ',
      KeyS: 'ㄴ',
      KeyU: 'ㅕ',
      KeyV: 'ㅍ',
      KeyX: 'ㅌ',
      KeyY: 'ㅛ',
      KeyZ: 'ㅋ',
    }
    window.addEventListener(
      'keydown',
      (event) => {
        if (!(event.ctrlKey || event.metaKey)) return
        const key = letters[event.code]
        if (key)
          Object.defineProperties(event, {
            key: { value: key, configurable: true },
            keyCode: { value: 229, configurable: true },
          })
      },
      true,
    )
  })
})

async function open(page: Page) {
  await page.goto('/')
  await page.locator('#edit').check()
  await page.setInputFiles('#file', fixture)
  const frame = page.frameLocator('#viewer iframe')
  await expect(frame.locator('footer.status-bar')).toContainText('모두 로드', { timeout: 30_000 })
  return frame
}

// Observe focus, selection and cell contents without moving the caret.
function read(frame: FrameLocator, address = 'A1') {
  return frame.locator('body').evaluate((_, address) => {
    type Workbook = {
      isCellEditing(): boolean
      getActiveRange(): { getA1Notation(): string; getWidth(): number; getHeight(): number } | null
      getActiveSheet(): {
        getRange(address: string): { getValue(): unknown; getCellStyleData(): unknown }
      }
    }
    const { univerAPI } = (
      window as unknown as {
        __seuofficeDebug: { univerAPI: { getActiveWorkbook(): Workbook } }
      }
    ).__seuofficeDebug
    const book = univerAPI.getActiveWorkbook()
    // Navigation briefly clears the old selection before publishing the new one.
    // Leave the expected address and dimensions to expect.poll.
    const range = book.getActiveRange()
    const cell = book.getActiveSheet().getRange(address)
    return {
      editing: book.isCellEditing(),
      range: range?.getA1Notation() ?? '',
      width: range?.getWidth() ?? 0,
      height: range?.getHeight() ?? 0,
      value: cell.getValue() ?? null,
      style: cell.getCellStyleData(),
    }
  }, address)
}

test('Excel navigation and selection stay in the grid', async ({ page }) => {
  const frame = await open(page)
  await select(frame, 'C1')
  for (const [key, range] of [
    ['ArrowDown', 'C2'],
    ['Shift+ArrowDown', 'C2:C3'],
    ['ControlOrMeta+Home', 'A1'],
    ['Tab', 'B1'],
    ['Shift+Tab', 'A1'],
    ['Enter', 'A2'],
    ['Shift+Enter', 'A1'],
    ['ArrowRight', 'B1'],
    ['Home', 'A1'],
    ['ControlOrMeta+ArrowRight', 'C1'],
    ['ControlOrMeta+Shift+ArrowLeft', 'A1:C1'],
  ] as const) {
    await page.keyboard.press(key)
    await expect.poll(async () => (await read(frame)).range, { message: key }).toBe(range)
  }
  await select(frame, 'B3')
  await page.keyboard.press('Control+Space')
  await expect.poll(async () => (await read(frame)).height).toBeGreaterThan(5)
  expect((await read(frame)).width).toBe(1)
  await select(frame, 'C2')
  await page.keyboard.press('Shift+Space')
  await expect.poll(async () => (await read(frame)).width).toBeGreaterThan(3)
  expect((await read(frame)).height).toBe(1)
  await select(frame, 'H8')
  await page.keyboard.press('ControlOrMeta+a')
  await expect.poll(async () => (await read(frame)).width).toBeGreaterThan(3)
  expect((await read(frame)).height).toBeGreaterThan(5)
})

for (const modifier of ['Control', 'Meta']) {
  test(`Korean ${modifier} shortcuts format cells and open Find and Replace`, async ({ page }) => {
    // Exercise both platform branches in Chromium. The shell and Univer
    // respectively use platform and appVersion to choose Mac key bindings.
    await page.addInitScript((mac) => {
      Object.defineProperties(navigator, {
        platform: { value: mac ? 'MacIntel' : 'Win32' },
        appVersion: { value: mac ? '5.0 (Macintosh)' : '5.0 (Windows)' },
      })
    }, modifier === 'Meta')
    const frame = await open(page)
    const { x, y } = await grid(frame)
    await page.mouse.click(x + 300, y + 150)
    await select(frame, 'D4')
    for (const [letter, style] of [
      ['b', { bl: 1 }],
      ['i', { bl: 1, it: 1 }],
      ['u', { bl: 1, it: 1, ul: { s: 1 } }],
    ] as const) {
      await page.keyboard.press(modifier + '+' + letter)
      await expect.poll(async () => (await read(frame, 'D4')).style).toMatchObject(style)
    }
    const panel = frame.locator('.find-replace-panel')
    for (const [letter, count] of [
      ['f', 1],
      ['h', 2],
    ] as const) {
      // A second press on the same cell within 500 ms starts editing.
      // Focus a different cell so the grid owns each shortcut.
      await page.mouse.click(x + 300 + count * 84, y + 150)
      await expect.poll(async () => (await read(frame)).editing).toBe(false)
      await page.keyboard.press(modifier + '+' + letter)
      await expect(panel, modifier + '+' + letter).toBeVisible()
      const fields = panel.locator('.fr-grid input:not([type="checkbox"])')
      await expect(fields).toHaveCount(count)
      await fields.first().fill('Hello')
      await expect(panel.locator('.fr-status')).toContainText('1', { timeout: 10_000 })
      await fields.first().press('Escape')
      await expect(panel).toBeHidden()
    }
  })
}

test('F2 edits existing text, Escape cancels, Alt+Enter wraps a line and Korean Ctrl+S saves', async ({
  page,
}) => {
  const frame = await open(page)
  await select(frame, 'A1')
  for (const [end, suffix] of [
    ['Escape', 'draft'],
    ['Enter', 'world'],
  ] as const) {
    await page.keyboard.press('F2')
    await expect.poll(async () => (await read(frame)).editing).toBe(true)
    await page.keyboard.type(suffix, { delay: 40 })
    await page.keyboard.press(end)
    await expect
      .poll(() => read(frame))
      .toMatchObject({ editing: false, value: end === 'Escape' ? 'Hello' : 'Helloworld' })
  }
  await select(frame, 'D2')
  await page.keyboard.type('first', { delay: 40 })
  await page.keyboard.press('Alt+Enter')
  await page.keyboard.type('second', { delay: 40 })
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await read(frame)).editing).toBe(false)
  await expect(page.locator('#status')).toContainText('저장 안 함')
  const download = page.waitForEvent('download')
  await page.keyboard.press('ControlOrMeta+s')
  const zip = unzipSync(readFileSync(await (await download).path()))
  expect(strFromU8(zip['xl/styles.xml']!)).toContain('wrapText="1"')
  const xml = strFromU8(zip['xl/worksheets/sheet1.xml']!)
  expect(xml).toContain('first')
  expect(xml).toContain('second')
})

test('Korean layout fill down/right, undo, redo, copy, cut and native paste', async ({
  page,
  context,
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const frame = await open(page)
  const value = (address: string) => expect.poll(async () => (await read(frame, address)).value)
  await select(frame, 'C1:C3')
  await page.keyboard.press('ControlOrMeta+d')
  await value('C3').toBe(5)
  await select(frame, 'C3:E3')
  await page.keyboard.press('ControlOrMeta+r')
  await value('E3').toBe(5)
  await page.keyboard.press('ControlOrMeta+z')
  await value('E3').toBeNull()
  await value('C3').toBe(5)
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await value('E3').toBe(5)
  for (const [action, from, to] of [
    ['c', 'A1', 'D1'],
    ['x', 'D1', 'E1'],
  ] as const) {
    await select(frame, from)
    await page.evaluate(() => navigator.clipboard.writeText('pending'))
    await page.keyboard.press('ControlOrMeta+' + action)
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).not.toBe('pending')
    await select(frame, to)
    await page.keyboard.press('ControlOrMeta+v')
    await value(to).toBe('Hello')
    await value(from).toBe(action === 'c' ? 'Hello' : null)
  }
})

test('a focused worksheet tab supports undo and both redo chords after duplication', async ({
  page,
}) => {
  const frame = await open(page)
  const source = frame.getByRole('tab', { name: 'Data', exact: true })
  const copy = frame.getByRole('tab', { name: 'Data (2)', exact: true })
  await source.click({ button: 'right' })
  await frame.getByRole('menuitem', { name: '시트 복사', exact: true }).click()
  for (const chord of ['Control+y', 'Meta+Shift+z']) {
    await expect(copy).toHaveAttribute('aria-selected', 'true')
    await copy.focus()
    await expect(copy).toBeFocused()
    await page.keyboard.press('ControlOrMeta+z')
    await expect(copy).toHaveCount(0)
    await source.focus()
    await expect(source).toBeFocused()
    await page.keyboard.press(chord)
    await expect(copy).toHaveAttribute('aria-selected', 'true')
  }
})
