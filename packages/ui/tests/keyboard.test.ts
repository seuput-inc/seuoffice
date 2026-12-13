import { describe, expect, it } from 'vitest'
import { isImeKey, shortcutKey } from '../src/keyboard'

describe('editor command keys', () => {
  for (const modifiers of [{ ctrlKey: true }, { metaKey: true }]) {
    it.each([...'CVXZYABIUFHS'].map((letter, i) => [letter, 'ㅊㅍㅌㅋㅛㅁㅠㅑㅕㄹㅗㄴ'[i]]))(
      'recognizes %s with a Korean layout',
      (letter, key) => {
        const event = { ...modifiers, key, code: 'Key' + letter }
        expect(shortcutKey(event)).toBe(letter.toLowerCase())
        const process = { ...event, key: 'Process', keyCode: 229 }
        expect(isImeKey(process)).toBe(false)
        expect(shortcutKey(process)).toBe(letter.toLowerCase())
        expect(isImeKey({ ...process, isComposing: true })).toBe(true)
      },
    )
  }
  it('preserves Latin remapping, plain text and non-letter keys', () => {
    expect(shortcutKey({ key: 'A', code: 'KeyQ', ctrlKey: true })).toBe('a')
    expect(shortcutKey({ key: 'ㅁ', code: 'KeyA' })).toBe('ㅁ')
    expect(shortcutKey({ key: '+', code: 'Equal', metaKey: true })).toBe('+')
  })
  it.each(['Enter', 'Tab', 'Escape', 'Backspace'])('leaves %s to the IME', (key) => {
    expect(isImeKey({ key, nativeEvent: { isComposing: true } })).toBe(true)
    expect(isImeKey({ key, keyCode: 229 })).toBe(true)
    expect(isImeKey({ key })).toBe(false)
  })
})
