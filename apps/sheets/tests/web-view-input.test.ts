// @vitest-environment jsdom
/**
 * A workbook opened for viewing (renderer/web-view-input.ts): Univer reads keys from a hidden
 * editable block per editor and focuses it on opening and on a press in the grid. A phone shows
 * its keyboard for a focused block that takes text, so in view mode each block takes none, while
 * it stays focusable for a hardware keyboard's moves and copies. The page gives it no focus on
 * opening, so a reading key pressed at the page body hands focus to the cell editor's block.
 */
import { DOCS_NORMAL_EDITOR_UNIT_ID_KEY } from '@univerjs/core'
import { beforeAll, describe, expect, it } from 'vitest'
import { blockEditingInput } from '../src/renderer/web-view-input'

/** A hidden editor block as Univer's DocSelectionRenderService builds one */
function univerEditor(id?: string): HTMLDivElement {
  const container = document.createElement('div')
  const parent = document.createElement('div')
  const input = document.createElement('div')
  input.contentEditable = 'true'
  input.dataset['uComp'] = 'editor'
  if (id) input.id = id
  parent.append(input)
  container.append(parent)
  document.body.append(container)
  return input
}

/** What a browser reports as the legacy key code of the keys these tests press */
const KEY_CODES: Record<string, number> = {
  ArrowRight: 39,
  ArrowDown: 40,
  PageDown: 34,
  a: 65,
  c: 67,
}

const settled = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0))

describe('view mode', () => {
  let early: HTMLDivElement
  beforeAll(() => {
    early = univerEditor()
    blockEditingInput()
  })

  it('leaves no Univer editor that takes text, made before or after it started', async () => {
    const late = univerEditor()
    await settled()
    for (const editor of [early, late]) {
      expect(editor.getAttribute('contenteditable')).toBe('false')
      expect(editor.getAttribute('inputmode')).toBe('none')
    }
  })

  it('keeps the editor focusable, so a keyboard copy still reaches Univer', async () => {
    const editor = univerEditor()
    await settled()
    editor.focus()
    expect(document.activeElement).toBe(editor)
    expect(editor.tabIndex).toBe(-1)
  })

  it("leaves the page's own fields alone: the find box is typed in", async () => {
    const find = document.createElement('input')
    document.body.append(find)
    await settled()
    expect(find.readOnly).toBe(false)
    expect(find.hasAttribute('inputmode')).toBe(false)
  })

  it('hands a reading key pressed at the page body to the cell editor, with focus, not others', async () => {
    const cell = univerEditor(`__editor_${DOCS_NORMAL_EDITOR_UNIT_ID_KEY}`)
    univerEditor('__editor_another')
    await settled()
    // Univer reads a key aimed at its own element, by the legacy key code
    const handed: string[] = []
    cell.addEventListener('keydown', (event) => {
      const mods = [event.ctrlKey && 'Ctrl', event.metaKey && 'Meta', event.shiftKey && 'Shift']
      handed.push(`${[...mods.filter(Boolean), event.key].join('+')}:${event.keyCode}`)
      event.preventDefault()
    })
    const press = (init: KeyboardEventInit): KeyboardEvent => {
      ;(document.activeElement as HTMLElement | null)?.blur()
      const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
      Object.defineProperty(event, 'keyCode', { value: KEY_CODES[init.key!] ?? 0 })
      document.body.dispatchEvent(event)
      return event
    }
    for (const init of [
      { key: 'ArrowDown' },
      { key: 'PageDown' },
      { key: 'a', ctrlKey: true },
      { key: 'c', metaKey: true },
      // the first key may already carry its modifiers: a selection to the edge of the data
      { key: 'ArrowRight', ctrlKey: true, shiftKey: true },
    ]) {
      expect(press(init).defaultPrevented, init.key).toBe(true)
      expect(document.activeElement, init.key).toBe(cell)
    }
    expect(handed).toEqual([
      'ArrowDown:40',
      'PageDown:34',
      'Ctrl+a:65',
      'Meta+c:67',
      'Ctrl+Shift+ArrowRight:39',
    ])
    for (const [key, code] of [
      ['ㅁ', 'KeyA'],
      ['ㅊ', 'KeyC'],
      ['ㄹ', 'KeyF'],
    ] as const) {
      expect(press({ key, code, ctrlKey: true }).defaultPrevented).toBe(true)
      expect(document.activeElement).toBe(cell)
    }
    expect(handed.slice(-3)).toEqual(['Ctrl+ㅁ:65', 'Ctrl+ㅊ:67', 'Ctrl+ㄹ:70'])
    expect(press({ key: 'ㅇ', code: 'KeyD', metaKey: true }).defaultPrevented).toBe(true)
    for (const init of [{ key: 'x' }, { key: 'v', ctrlKey: true }, { key: 'c', altKey: true }]) {
      press(init)
      expect(document.activeElement, init.key).toBe(document.body)
    }
    // a key pressed at one of the page's own controls stays with it
    const field = document.createElement('input')
    document.body.append(field)
    field.focus()
    field.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
    expect(document.activeElement).toBe(field)
  })
})
