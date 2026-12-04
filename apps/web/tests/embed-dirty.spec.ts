import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { expect, test, type Page } from '@playwright/test'

/**
 * The unsaved-changes flag a page reports to its host (`dirty`) must follow
 * edits only. A host saves on it or warns before leaving, so a document that
 * was only opened must never report itself changed, not even for a moment.
 */

const repo = fileURLToPath(new URL('../../..', import.meta.url))

/** The embed messages the launcher (the pages' host) received, in order: `ready`, `opened`, `dirty:true`… */
async function recordEmbedMessages(page: Page): Promise<() => Promise<string[]>> {
  await page.addInitScript(() => {
    if (window.top !== window) return
    const seen: string[] = []
    ;(window as unknown as { embedMessages: string[] }).embedMessages = seen
    window.addEventListener(
      'message',
      (event: MessageEvent<{ type?: unknown; dirty?: unknown }>) => {
        const data = event.data
        if (!data || typeof data.type !== 'string') return
        seen.push(data.type === 'dirty' ? `dirty:${String(data.dirty)}` : data.type)
      },
    )
  })
  return () => page.evaluate(() => (window as unknown as { embedMessages: string[] }).embedMessages)
}

test('docs: opening a document reports no unsaved changes; typing does', async ({ page }) => {
  const messages = await recordEmbedMessages(page)
  await page.goto('/')
  // open for editing: the typing below needs an editable page
  await page.check('#edit')
  await page.setInputFiles('#file', {
    name: 'simple.docx',
    buffer: readFileSync(`${repo}fixtures/generated/simple.docx`),
    mimeType: 'application/octet-stream',
  })
  await expect.poll(messages, { timeout: 30_000 }).toContain('opened')
  const frame = page.frameLocator('#viewer iframe')
  const editor = frame.locator('.ProseMirror').first()
  await expect(editor).toBeVisible({ timeout: 30_000 })
  await expect(frame.getByText('第一段。').first()).toBeVisible()
  // the open's deferred work (fonts, layout, the editable state) has run its course
  await page.waitForTimeout(1500)
  expect(await messages()).not.toContain('dirty:true')

  await editor.click()
  await page.keyboard.type('x')
  await expect.poll(messages).toContain('dirty:true')
})
