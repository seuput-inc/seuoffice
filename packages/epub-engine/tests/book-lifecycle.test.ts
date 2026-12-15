import { describe, expect, it } from 'vitest'
import { openBookCount, openEpub } from '../src/open'
import { saveEpub } from '../src/save'
import { buildTranslatedEpub, epubTocLabels, epubTranslationUnits } from '../src/translate'
import type { EpubBook } from '../src/types'
import { buildEpub, epub3Files } from './helpers'
import { translateBookBytes } from './translate-helpers'

async function opened(): Promise<EpubBook> {
  const result = await openEpub(await buildEpub(epub3Files()))
  if (!result.ok) throw new Error(result.reason)
  return result.book
}

describe('book handles', () => {
  it('holds one engine book per open book and lets it go on close', async () => {
    const before = openBookCount()
    const a = await opened()
    const b = await opened()
    expect(openBookCount()).toBe(before + 2)
    a.close()
    expect(openBookCount()).toBe(before + 1)
    b.close()
    expect(openBookCount()).toBe(before)
  })

  it('closes once: a second close does nothing and does not let another book go', async () => {
    const before = openBookCount()
    const a = await opened()
    const b = await opened()
    a.close()
    a.close()
    expect(openBookCount()).toBe(before + 1)
    expect(await b.read('mimetype')).not.toBeNull()
    b.close()
  })

  it('refuses reads of a closed book instead of answering for another', async () => {
    const a = await opened()
    a.close()
    const b = await opened()
    try {
      await expect(a.read('mimetype')).rejects.toThrow(/closed/)
      await expect(a.readText('OEBPS/text/c2.xhtml')).rejects.toThrow(/closed/)
      await expect(a.readForRendering('OEBPS/text/c2.xhtml')).rejects.toThrow(/closed/)
      expect(() => a.has('mimetype')).toThrow(/closed/)
      expect(await b.read('mimetype')).not.toBeNull()
    } finally {
      b.close()
    }
  })

  it('refuses to save or translate a closed book', async () => {
    const book = await opened()
    book.close()
    const saved = await saveEpub(book, {})
    expect(saved.ok).toBe(false)
    if (!saved.ok) expect(saved.reason).toBe('not-opened')
    await expect(epubTranslationUnits(book)).rejects.toThrow(/closed/)
    await expect(epubTocLabels(book)).rejects.toThrow(/closed/)
  })

  it('a refused open, a save from bytes and a translated build hold no book', async () => {
    const before = openBookCount()
    const refused = await openEpub(new Uint8Array([1, 2, 3]))
    expect(refused.ok).toBe(false)
    const bytes = await buildEpub(epub3Files())
    const saved = await saveEpub(bytes, {})
    expect(saved.ok).toBe(true)
    const built = await buildTranslatedEpub(await translateBookBytes(), {
      kind: 'translated',
      lang: 'ko',
      results: new Map(),
    })
    expect(built.ok).toBe(true)
    expect(openBookCount()).toBe(before)
  })

  it('a save of an open book leaves it open and readable', async () => {
    const book = await opened()
    const before = openBookCount()
    try {
      const saved = await saveEpub(book, {})
      expect(saved.ok).toBe(true)
      expect(openBookCount()).toBe(before)
      expect(await book.read('mimetype')).not.toBeNull()
    } finally {
      book.close()
    }
  })
})
