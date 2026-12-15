import { join } from 'node:path'
import { expect, test } from '@playwright/test'
import {
  BUNDLE_HOST,
  buildEmbedScript,
  embed,
  expectOpened,
  HOST_NAME,
  origin,
  repo,
  serveHostAndBundle,
  type HostWindow,
} from './cross-origin-embed'

test.beforeAll(buildEmbedScript)

test('the initial scheme is light before any scripts run', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.route('**/*.js', (route) => route.abort())
  for (const path of ['/', '/docs/', '/sheets/', '/slides/', '/pdf/', '/hwp/']) {
    await page.goto(path)
    await expect(page.locator('html')).toHaveCSS('color-scheme', 'light')
    await expect(page.locator('meta[name=color-scheme]')).toHaveAttribute('content', 'light')
  }
})

test('dark is applied before the launcher or editor module loads', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' })
  await page.route('**/assets/*.js', (route) => route.abort())
  for (const path of ['/', '/docs/', '/sheets/', '/slides/', '/pdf/', '/hwp/']) {
    await page.goto(path + '?theme=dark')
    await expect(page.locator('html')).toHaveCSS('color-scheme', 'dark')
    await expect(page.locator('meta[name=color-scheme]')).toHaveAttribute('content', 'dark')
  }
})

for (const [app, file] of [
  ['docs', 'fixtures/generated/simple.docx'],
  ['sheets', 'apps/sheets/fixtures/generated/compatibility-edit.xlsx'],
  ['slides', 'packages/pptx-engine/tests/fixtures/01_standard_business.pptx'],
  ['pdf', 'apps/pdf/tests/fixtures/plain-sample.pdf'],
  ['hwp', 'apps/hwp/tests/fixtures/memo.hwp'],
] as const) {
  test(`a cross-origin ${app} frame follows live theme changes`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: 'dark' })
    const { host, bundle } = await serveHostAndBundle()
    try {
      if (app === 'hwp') {
        // The outer frame can keep the seed in memory but the studio cannot see it.
        await page.addInitScript(() => {
          if (window !== window.top && window.parent === window.top) {
            Object.defineProperty(window, 'localStorage', {
              configurable: true,
              get() {
                throw new DOMException('Blocked', 'SecurityError')
              },
            })
          }
        })
      }
      await embed(page, origin(host, HOST_NAME), origin(bundle, BUNDLE_HOST), {
        file: join(repo, file),
        mode: 'edit',
      })
      await expectOpened(page)
      const editor = page.frameLocator('#viewer iframe')
      for (const change of [undefined, 'dark', 'light'] as const) {
        if (change)
          await page.evaluate(
            (theme) => (window as unknown as HostWindow).embedded.setTheme(theme),
            change,
          )
        const expected = change ?? 'light'
        await expect(page.locator('#viewer iframe')).toHaveCSS('color-scheme', expected)
        await expect(editor.locator('html')).toHaveCSS('color-scheme', expected)
        await expect(editor.locator('html')).toHaveAttribute('data-theme', expected)
        await expect(editor.locator('meta[name=color-scheme]')).toHaveAttribute('content', expected)
        if (app === 'hwp') {
          const studio = editor.frameLocator('iframe[src*="studio/index.html"]')
          await expect(studio.locator('html')).toHaveAttribute('data-theme-effective', expected)
        }
      }
    } finally {
      await Promise.all([host.close(), bundle.close()])
    }
  })
}
