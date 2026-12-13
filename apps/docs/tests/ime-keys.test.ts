import { Editor } from '@tiptap/core'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { editorExtensions } from '../src/renderer/editor/extensions'

const paragraph = (text: string) => ({
  type: 'docParagraph',
  content: [{ type: 'text', text }],
})

let editor: Editor
afterEach(() => {
  editor.view.dom.remove()
  editor.destroy()
})

function open(place: 'paragraph' | 'cell') {
  const content =
    place === 'paragraph'
      ? [paragraph('한글')]
      : [
          {
            type: 'docTable',
            content: [
              {
                type: 'docTableRow',
                content: ['한글', '말'].map((value) => ({
                  type: 'docTableCell',
                  content: [paragraph(value)],
                })),
              },
            ],
          },
        ]
  editor = new Editor({
    element: document.createElement('div'),
    extensions: editorExtensions,
    content: { type: 'doc', content },
  })
  const from = place === 'paragraph' ? 1 : 4
  editor.commands.setTextSelection({ from, to: from + 2 })
}

function press(key: string, init: KeyboardEventInit) {
  const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init })
  editor.view.dom.dispatchEvent(event)
  return event.defaultPrevented
}

describe.each(['paragraph', 'cell'] as const)('Korean input in a %s', (place) => {
  it.each([
    ['ㅠ', 'KeyB', 'bold'],
    ['ㅑ', 'KeyI', 'italic'],
    ['ㅕ', 'KeyU', 'underline'],
  ])('toggles the mark with %s without a legacy keyCode', (key, code, mark) => {
    open(place)
    expect(press(key, { code, ctrlKey: true })).toBe(true)
    expect(editor.isActive(mark)).toBe(true)
    expect(press(key, { code, ctrlKey: true })).toBe(true)
    expect(editor.isActive(mark)).toBe(false)
  })

  it('undoes and redoes exactly one edit with Korean keys', () => {
    open(place)
    const initial = editor.state.doc
    editor.commands.insertContent('수정')
    const edited = editor.state.doc
    expect(press('ㅋ', { code: 'KeyZ', ctrlKey: true })).toBe(true)
    expect(editor.state.doc.eq(initial)).toBe(true)
    expect(press('ㅛ', { code: 'KeyY', ctrlKey: true })).toBe(true)
    expect(editor.state.doc.eq(edited)).toBe(true)
  })

  it.each(['Enter', 'Tab', 'Backspace', 'Escape'])(
    'leaves %s to the IME, even at the composition boundary',
    (key) => {
      open(place)
      const { doc, selection } = editor.state
      for (const init of [{ isComposing: true }, { keyCode: 229 }]) {
        expect(press(key, init)).toBe(false)
        expect(editor.state.doc.eq(doc)).toBe(true)
        expect(editor.state.selection.eq(selection)).toBe(true)
      }
    },
  )
})

it('selects the entire document and leaves clipboard events native', () => {
  open('cell')
  expect(press('ㅁ', { code: 'KeyA', ctrlKey: true })).toBe(true)
  const { from, to } = editor.state.selection
  expect(editor.state.doc.textBetween(from, to)).toBe('한글말')
  for (const [key, code] of [
    ['ㅊ', 'KeyC'],
    ['ㅌ', 'KeyX'],
    ['ㅍ', 'KeyV'],
  ]) {
    expect(press(key, { code, ctrlKey: true })).toBe(false)
  }
})

it('accepts Process with a command modifier, but never during composition or in read mode', () => {
  open('paragraph')
  const init = { code: 'KeyB', keyCode: 229, metaKey: true }
  expect(press('Process', { ...init, isComposing: true })).toBe(false)
  expect(press('Process', { ...init, altKey: true })).toBe(false)
  expect(press('Process', init)).toBe(true)
  expect(editor.isActive('bold')).toBe(true)
  expect(press('ㅋ', { code: 'KeyZ', metaKey: true })).toBe(true)
  expect(editor.isActive('bold')).toBe(false)
  expect(press('ㅋ', { code: 'KeyZ', metaKey: true, shiftKey: true })).toBe(true)
  expect(editor.isActive('bold')).toBe(true)
  editor.setEditable(false)
  expect(press('Process', init)).toBe(false)
  expect(editor.isActive('bold')).toBe(true)
})

it.each([
  ['ㅗ', 'KeyH', 72],
  ['ㅇ', 'KeyD', 68],
] as const)(
  'does not delete the selection before opening a dialog with Ctrl+%s on macOS',
  (key, code, keyCode) => {
    const platform = vi.spyOn(navigator, 'platform', 'get').mockReturnValue('MacIntel')
    try {
      open('paragraph')
      const { doc, selection } = editor.state
      press(key, { code, keyCode, ctrlKey: true })
      expect(editor.state.doc.eq(doc)).toBe(true)
      expect(editor.state.selection.eq(selection)).toBe(true)
    } finally {
      platform.mockRestore()
    }
  },
)

it('formats a native backward selection before selectionchange fires', () => {
  open('cell')
  const { dom } = editor.view
  document.body.append(dom)
  editor.commands.setTextSelection(6)
  editor.view.focus()
  const text = editor.view.domAtPos(5).node
  document.getSelection()!.setBaseAndExtent(text, 2, text, 0)
  expect(press('ㅠ', { code: 'KeyB', ctrlKey: true })).toBe(true)
  expect(dom.querySelector('td strong')?.textContent).toBe('한글')
})

it('splits at the native caret after select all before selectionchange fires', () => {
  open('paragraph')
  const { dom } = editor.view
  document.body.append(dom)
  editor.view.focus()
  expect(press('ㅁ', { code: 'KeyA', ctrlKey: true })).toBe(true)
  document.getSelection()!.collapse(editor.view.domAtPos(2).node, 2)
  expect(press('Enter', { code: 'Enter' })).toBe(true)
  expect(Array.from(dom.querySelectorAll('p'), (p) => p.textContent)).toEqual(['한글', ''])
})
