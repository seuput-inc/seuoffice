// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { normalizeGridShortcut, shortcutKey } from '../src/shared/shortcut-key'

describe('grid command keys', () => {
  it('restores the shortcut code for Univer on the same event without changing what was typed', () => {
    const event = new KeyboardEvent('keydown', {
      code: 'KeyA',
      key: 'ㅁ',
      ctrlKey: true,
      keyCode: 229,
    })
    normalizeGridShortcut(event)
    expect([event.key, event.keyCode, event.defaultPrevented]).toEqual(['ㅁ', 65, false])
    expect(shortcutKey(event)).toBe('a')
    const meta = new KeyboardEvent('keydown', { code: 'KeyB', key: 'ㅠ', metaKey: true })
    normalizeGridShortcut(meta)
    expect(meta.keyCode).toBe(66)
  })

  it('leaves composition, plain typing, consumed keys, AltGr and valid layout mappings alone', () => {
    for (const init of [
      { isComposing: true },
      { ctrlKey: false },
      { altKey: true },
      { key: 'q', keyCode: 81 },
      { code: 'Lang2' },
      { cancelable: true },
    ]) {
      const event = new KeyboardEvent('keydown', {
        code: 'KeyA',
        key: 'ㅁ',
        ctrlKey: true,
        keyCode: 229,
        ...init,
      })
      if (event.cancelable) event.preventDefault()
      const before = event.keyCode
      normalizeGridShortcut(event)
      expect(event.keyCode).toBe(before)
    }
    expect(shortcutKey(new KeyboardEvent('keydown', { code: 'KeyA', key: 'q' }))).toBe('q')
    expect(shortcutKey(new KeyboardEvent('keydown', { key: 'S' }))).toBe('s')
  })
})
