/**
 * The web embed's view mode takes no input that starts an edit: Univer opens its cell editor (and
 * the formula bar's) on a typed character, Enter, F2, a double click, a paste or a drop, and shows
 * what is typed even while the guards (decision 0014) refuse to commit it. These events are stopped
 * before Univer hears them. Moving, selecting, copying, finding and zooming go through, and so do
 * the page's own text fields (the find panel, the Go To box), where typing is the reading tool.
 *
 * A press is stopped where it only starts an edit: on the formula bar's content line, which would
 * take the caret, and on the selected sheet tab, where Univer starts a rename on the second press
 * and a reorder on a long one. A press on another tab switches sheets and goes through.
 *
 * Univer reads keys from a hidden editable block per editor and focuses it on opening and on every
 * press in the grid, which brings up a phone's keyboard though nothing can be typed. Each such block
 * takes no text and asks for no keyboard here. It stays focusable, so a keyboard's moves and copies
 * still reach Univer, which takes them only while that block holds focus. The page no longer hands
 * it focus on opening, so a reader with a keyboard alone would press keys at the page body: a
 * reading key there (a move, select all, copy, find) goes to the cell editor's block, with focus.
 */
import { DOCS_NORMAL_EDITOR_UNIT_ID_KEY } from '@univerjs/core'
import { shortcutKey, shortcutKeyCode } from '../shared/shortcut-key'

const EDIT_KEYS = new Set(['Enter', 'F2', 'Delete', 'Backspace'])
const EDIT_CHORDS = new Set(['v', 'x', 'z', 'y', 'd', 'r', 'b', 'i', 'u', 'k', 'e', ';', ':'])

const PRESS_STARTS_EDIT =
  '[data-u-comp="formula-bar"] canvas, [data-u-comp="slide-tab-item"][aria-selected="true"]'

const inTextField = (target: EventTarget | null): boolean =>
  target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement

function startsEdit(event: KeyboardEvent): boolean {
  if (event.isComposing) return true
  if (event.ctrlKey || event.metaKey) return EDIT_CHORDS.has(shortcutKey(event))
  return event.key.length === 1 || EDIT_KEYS.has(event.key)
}

const UNIVER_EDITOR = '[data-u-comp="editor"]'
/** The block docs-ui reads the cell editor's keys from: `__editor_` and the editor's unit id */
const CELL_EDITOR_ID = `__editor_${DOCS_NORMAL_EDITOR_UNIT_ID_KEY}`

const READING_KEYS = new Set([
  'ArrowUp',
  'ArrowDown',
  'ArrowLeft',
  'ArrowRight',
  'Home',
  'End',
  'PageUp',
  'PageDown',
])
const READING_CHORDS = new Set(['a', 'c', 'f'])

/** A move with any modifier (Shift extends the selection, Ctrl or Cmd jumps), or select all, copy, find */
function readingKey(event: KeyboardEvent): boolean {
  if (event.isComposing) return false
  if (READING_KEYS.has(event.key)) return true
  if (event.altKey) return false
  return (event.ctrlKey || event.metaKey) && READING_CHORDS.has(shortcutKey(event))
}

/**
 * Univer reads a key only when it is aimed at one of its own elements, so a reading key pressed
 * at the page body goes to the cell editor's block instead, which takes focus for it.
 */
function handReadingKeysToGrid(): void {
  window.addEventListener(
    'keydown',
    (event) => {
      if (event.target !== document.body && event.target !== document.documentElement) return
      const editor = readingKey(event) ? document.getElementById(CELL_EDITOR_ID) : null
      if (!editor) return
      editor.focus()
      const handed = new KeyboardEvent('keydown', {
        key: event.key,
        code: event.code,
        location: event.location,
        repeat: event.repeat,
        ctrlKey: event.ctrlKey,
        shiftKey: event.shiftKey,
        altKey: event.altKey,
        metaKey: event.metaKey,
        bubbles: true,
        cancelable: true,
      })
      // Univer finds its shortcuts by the legacy key code, which a made event does not carry
      Object.defineProperty(handed, 'keyCode', { value: shortcutKeyCode(event) })
      event.stopImmediatePropagation()
      editor.dispatchEvent(handed)
      if (handed.defaultPrevented) event.preventDefault()
    },
    true,
  )
}

function takeNoText(editor: HTMLElement): void {
  if (editor.getAttribute('contenteditable') === 'false') return
  editor.setAttribute('contenteditable', 'false')
  editor.setAttribute('inputmode', 'none')
  editor.tabIndex = -1
}

function keepEditorsFromText(): void {
  const settle = (node: Node): void => {
    if (!(node instanceof HTMLElement)) return
    if (node.matches(UNIVER_EDITOR)) takeNoText(node)
    for (const editor of node.querySelectorAll<HTMLElement>(UNIVER_EDITOR)) takeNoText(editor)
  }
  settle(document.documentElement)
  new MutationObserver((records) => {
    for (const record of records) record.addedNodes.forEach(settle)
  }).observe(document.documentElement, { childList: true, subtree: true })
}

export function blockEditingInput(): void {
  keepEditorsFromText()
  handReadingKeysToGrid()
  const stop = (event: Event): void => {
    event.preventDefault()
    event.stopImmediatePropagation()
  }
  window.addEventListener(
    'keydown',
    (event) => {
      if (!inTextField(event.target) && startsEdit(event)) stop(event)
    },
    true,
  )
  for (const type of ['beforeinput', 'compositionstart', 'paste', 'cut', 'drop', 'dblclick']) {
    window.addEventListener(
      type,
      (event) => {
        if (!inTextField(event.target)) stop(event)
      },
      true,
    )
  }
  for (const type of ['pointerdown', 'mousedown']) {
    window.addEventListener(
      type,
      (event) => {
        if (event.target instanceof Element && event.target.closest(PRESS_STARTS_EDIT)) stop(event)
      },
      true,
    )
  }
}
