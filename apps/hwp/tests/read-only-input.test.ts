// @vitest-environment jsdom
/**
 * The hidden field a read-only studio reads its keys from (studio-plugin/read-only.mjs
 * readOnlyInput): a phone shows its keyboard for a focused field that takes text, so the field
 * takes none. The studio's own calls focus it only during a mouse press, never on opening or on a
 * tap, and a reading key or a copy aimed at the page hands focus and the event to it, so a reader
 * with a keyboard alone, or a hardware keyboard after a tap, still moves, selects and copies.
 */
import { afterEach, describe, expect, it } from 'vitest'
import { readOnlyInput, readingKey } from '../studio-plugin/read-only.mjs'

function press(type: 'pointerdown' | 'pointerup', pointerType: string, at: Element): void {
  at.dispatchEvent(Object.assign(new Event(type, { bubbles: true }), { pointerType }))
}

/** What a browser reports as the legacy key code of the keys these tests press */
const KEY_CODES: Record<string, number> = {
  ArrowLeft: 37,
  ArrowRight: 39,
  ArrowDown: 40,
  PageDown: 34,
  a: 65,
  c: 67,
}

const nextTask = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0))

/** The studio's page with its key field, and the keys and copies that field received */
function studio() {
  const surface = document.createElement('div')
  const field = document.createElement('textarea')
  field.setAttribute('aria-label', '문서 편집 입력')
  document.body.append(surface, field)
  const keys: string[] = []
  field.addEventListener('keydown', (event) => {
    // the studio reads the legacy key code of the key it is handed too
    expect(event.keyCode).toBe(KEY_CODES[event.key] ?? 0)
    const mods = [
      event.ctrlKey && 'Ctrl',
      event.metaKey && 'Meta',
      event.altKey && 'Alt',
      event.shiftKey && 'Shift',
    ]
    keys.push([...mods.filter(Boolean), event.key].join('+'))
    // the studio selects all itself, and leaves a copy key to the browser's copy
    if ((event.ctrlKey || event.metaKey) && event.key === 'a') event.preventDefault()
  })
  field.addEventListener('copy', (event) => {
    event.clipboardData?.setData('text/plain', 'the selected text')
    event.preventDefault()
  })
  const pageKeys: string[] = []
  document.addEventListener('keydown', (event) => {
    if (event.target !== field) pageKeys.push(event.key)
  })
  // the copy command the browser runs for a page: a copy event aimed at the focused element
  const commands: string[] = []
  document.execCommand = (command: string) => {
    commands.push(command)
    document.activeElement?.dispatchEvent(new Event('copy', { bubbles: true, cancelable: true }))
    return true
  }
  readOnlyInput(field, window, surface)
  return { surface, field, keys, pageKeys, commands }
}

function key(at: Element, init: KeyboardEventInit): KeyboardEvent {
  const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
  Object.defineProperty(event, 'keyCode', { value: KEY_CODES[init.key!] ?? 0 })
  at.dispatchEvent(event)
  return event
}

afterEach(() => {
  document.body.replaceChildren()
})

describe('the key field of a read-only studio', () => {
  it('takes no text and asks for no keyboard', () => {
    const { field } = studio()
    expect(field.readOnly).toBe(true)
    expect(field.getAttribute('inputmode')).toBe('none')
    expect(field.tabIndex).toBe(-1)
  })

  it("stays unfocused by the studio's calls when the document opens and on a touch or pen tap", async () => {
    const { surface, field } = studio()
    field.focus()
    expect(document.activeElement).not.toBe(field)
    for (const pointer of ['touch', 'pen']) {
      press('pointerdown', pointer, surface)
      field.focus()
      press('pointerup', pointer, surface)
      field.focus()
      await nextTask()
      expect(document.activeElement, pointer).not.toBe(field)
    }
  })

  it('takes focus during a mouse press, and no longer once the press is over', async () => {
    const { surface, field } = studio()
    press('pointerdown', 'mouse', surface)
    field.focus()
    expect(document.activeElement).toBe(field)
    press('pointerup', 'mouse', surface)
    // a click that follows in the same turn still may
    field.blur()
    field.focus()
    expect(document.activeElement).toBe(field)
    field.blur()
    await nextTask()
    field.focus()
    expect(document.activeElement).not.toBe(field)
  })

  it('gives a tapped page area focus, which takes no text, so a hardware keyboard reaches it', () => {
    const { surface, field } = studio()
    surface.tabIndex = 0
    press('pointerdown', 'touch', surface)
    expect(document.activeElement).toBe(surface)
    key(document.activeElement!, { key: 'a', metaKey: true })
    expect(document.activeElement).toBe(field)
  })

  it('drops a mouse press at once when a tap follows', () => {
    const { surface, field } = studio()
    press('pointerdown', 'mouse', surface)
    press('pointerdown', 'touch', surface)
    field.focus()
    expect(document.activeElement).not.toBe(field)
  })

  it('hands the reading keys pressed at the page to itself, once, and takes focus for them', () => {
    const { surface, field, keys, pageKeys, commands } = studio()
    for (const [at, init] of [
      [document.body, { key: 'ArrowDown' }],
      [surface, { key: 'PageDown' }],
      [document.body, { key: 'a', ctrlKey: true }],
      [document.body, { key: 'c', metaKey: true }],
      // the first key may already carry its modifiers: a selection by word, or to the line end
      [surface, { key: 'ArrowRight', metaKey: true, shiftKey: true }],
      [surface, { key: 'ArrowLeft', ctrlKey: true, altKey: true, shiftKey: true }],
    ] as const) {
      const event = key(at, init)
      if (init.key.length === 1) expect(event.defaultPrevented, init.key).toBe(true)
    }
    expect(keys).toEqual([
      'ArrowDown',
      'PageDown',
      'Ctrl+a',
      'Meta+c',
      'Meta+Shift+ArrowRight',
      'Ctrl+Alt+Shift+ArrowLeft',
    ])
    expect(pageKeys).toEqual([])
    expect(document.activeElement).toBe(field)
    expect(commands).toEqual(['copy'])
  })

  it('copies once on a copy key the studio leaves alone, and not when it copies itself', () => {
    const { surface, field, commands } = studio()
    const copies: Event[] = []
    field.addEventListener('copy', (event) => copies.push(event))
    // focused by a click, the field takes the keys itself
    press('pointerdown', 'mouse', surface)
    field.focus()
    // on some engines the browser starts no copy for a field that takes no text
    const leftAlone = key(field, { key: 'c', ctrlKey: true })
    expect(leftAlone.defaultPrevented).toBe(true)
    expect(commands).toEqual(['copy'])
    expect(copies).toHaveLength(1)
    // a copy the studio makes itself (a selected picture or table) is not made a second time
    field.addEventListener('keydown', (event) => event.preventDefault(), { once: true })
    key(field, { key: 'c', metaKey: true })
    key(field, { key: 'c', ctrlKey: true, altKey: true })
    expect(commands).toEqual(['copy'])
  })

  it('hands Korean select and find to the studio and copies once on either target', () => {
    const { surface, field, keys, commands } = studio()
    key(surface, { key: 'ㅁ', code: 'KeyA', ctrlKey: true })
    key(surface, { key: 'ㅊ', code: 'KeyC', metaKey: true })
    key(field, { key: 'ㅊ', code: 'KeyC', ctrlKey: true })
    key(surface, { key: 'ㄹ', code: 'KeyF', metaKey: true })
    key(surface, { key: 'ㅊ', code: 'KeyC', ctrlKey: true, altKey: true })
    key(surface, { key: 'ㅊ', code: 'KeyC' })
    expect(keys).toEqual(['Ctrl+ㅁ', 'Meta+ㅊ', 'Ctrl+ㅊ', 'Meta+ㄹ'])
    expect(commands).toEqual(['copy', 'copy'])
  })

  it('leaves alone the keys that edit, and the keys of the controls around the page', () => {
    const { field, keys, pageKeys } = studio()
    const button = document.createElement('button')
    document.body.append(button)
    key(document.body, { key: 'x' })
    key(document.body, { key: 'v', ctrlKey: true })
    key(document.body, { key: 'Backspace' })
    key(button, { key: 'ArrowDown' })
    expect(keys).toEqual([])
    expect(pageKeys).toEqual(['x', 'v', 'Backspace', 'ArrowDown'])
    expect(document.activeElement).not.toBe(field)
  })

  it('leaves the keys and copies of a field, list or editable block on the page area to it', () => {
    const { surface, field, keys, pageKeys, commands } = studio()
    const own = [
      Object.assign(document.createElement('input'), { className: 'form-edit-input' }),
      document.createElement('textarea'),
      document.createElement('select'),
      document.createElement('div'),
    ]
    own[3]!.setAttribute('contenteditable', 'true')
    surface.append(...own)
    for (const control of own) {
      key(control, { key: 'ArrowLeft' })
      key(control, { key: 'c', ctrlKey: true })
      control.dispatchEvent(new Event('copy', { bubbles: true }))
    }
    expect(keys).toEqual([])
    expect(pageKeys).toEqual(Array.from({ length: own.length }, () => ['ArrowLeft', 'c']).flat())
    expect(document.activeElement).not.toBe(field)
    expect(commands).toEqual([])
  })

  it('puts on the clipboard what it copies when a copy is aimed at the page', () => {
    // jsdom has no clipboard data: the browser's two classes, as far as the copy uses them
    class DataTransfer {
      readonly #data = new Map<string, string>()
      get types(): string[] {
        return [...this.#data.keys()]
      }
      setData(type: string, value: string): void {
        this.#data.set(type, value)
      }
      getData(type: string): string {
        return this.#data.get(type) ?? ''
      }
    }
    class ClipboardEvent extends Event {
      readonly clipboardData: DataTransfer | null
      constructor(type: string, init: EventInit & { clipboardData?: DataTransfer }) {
        super(type, init)
        this.clipboardData = init.clipboardData ?? null
      }
    }
    Object.assign(window, { DataTransfer, ClipboardEvent })
    studio()
    const clipboard = new DataTransfer()
    const copy = new ClipboardEvent('copy', {
      clipboardData: clipboard,
      bubbles: true,
      cancelable: true,
    })
    document.body.dispatchEvent(copy)
    expect(copy.defaultPrevented).toBe(true)
    expect(clipboard.getData('text/plain')).toBe('the selected text')
  })
})

describe('a reading key', () => {
  it('moves, selects all, copies or finds, and nothing else', () => {
    const read = (init: KeyboardEventInit) => readingKey(new KeyboardEvent('keydown', init))
    for (const init of [
      { key: 'ArrowUp' },
      { key: 'Home', shiftKey: true },
      { key: 'PageDown' },
      { key: 'A', ctrlKey: true, shiftKey: false },
      { key: 'c', metaKey: true },
      { key: 'f', ctrlKey: true },
      { key: 'ArrowRight', metaKey: true, shiftKey: true },
      { key: 'End', ctrlKey: true, shiftKey: true },
      { key: 'ArrowDown', altKey: true },
      { key: 'PageUp', shiftKey: true },
    ]) {
      expect(read(init), JSON.stringify(init)).toBe(true)
    }
    for (const init of [
      { key: 'a' },
      { key: 'Enter' },
      { key: 'Delete' },
      { key: 'v', ctrlKey: true },
      { key: 'x', metaKey: true },
      { key: 'c', altKey: true, ctrlKey: true },
    ]) {
      expect(read(init), JSON.stringify(init)).toBe(false)
    }
  })
})
