// @vitest-environment jsdom
/**
 * The hidden field a read-only studio reads its keys from (studio-plugin/read-only.mjs
 * readOnlyInput): a phone shows its keyboard for a focused field that takes text, so the field
 * takes none, and it is focused only after a mouse press, never on opening or on a tap.
 */
import { afterEach, describe, expect, it } from 'vitest'
import { readOnlyInput } from '../studio-plugin/read-only.mjs'

function press(pointerType: string): void {
  document.body.dispatchEvent(
    Object.assign(new Event('pointerdown', { bubbles: true }), { pointerType }),
  )
}

function keyField(): HTMLTextAreaElement {
  const field = document.createElement('textarea')
  field.setAttribute('aria-label', '문서 편집 입력')
  document.body.append(field)
  return readOnlyInput(field, window)
}

afterEach(() => {
  document.body.replaceChildren()
})

describe('the key field of a read-only studio', () => {
  it('takes no text and asks for no keyboard', () => {
    const field = keyField()
    expect(field.readOnly).toBe(true)
    expect(field.getAttribute('inputmode')).toBe('none')
    expect(field.tabIndex).toBe(-1)
  })

  it('stays unfocused when the document opens and after a touch or pen tap', () => {
    const field = keyField()
    field.focus()
    expect(document.activeElement).not.toBe(field)
    for (const pointer of ['touch', 'pen']) {
      press(pointer)
      field.focus()
      expect(document.activeElement, pointer).not.toBe(field)
    }
  })

  it('takes focus after a mouse press, so the reading keys reach the studio', () => {
    const field = keyField()
    press('mouse')
    field.focus()
    expect(document.activeElement).toBe(field)
    field.blur()
    // a tap after the mouse puts focus back under the tap's rule
    press('touch')
    field.focus()
    expect(document.activeElement).not.toBe(field)
  })
})
