/**
 * A studio that shows a document and cannot change it: the web build's page opened only to view
 * one (any mode but `?mode=edit`, apps/hwp/src/web/bridge.ts). The studio has no read-only mode of
 * its own; its form mode still lets form fields, form objects, object drags and plugin edits
 * through, so this is three gates the studio-read-only-* patches put in place:
 *
 * - commands (menus, toolbar, right-click, shortcuts): only the ones that read stay enabled;
 * - edit operations (typing, deleting, pasting, plugin transactions): the input handler refuses
 *   them before they run, as it refuses an edit outside a field in form mode;
 * - the engine document: every call that changes it throws, whatever path reaches it (an object
 *   drag, a form object click, IME composition), so a path the first two miss changes nothing.
 *
 * Its hidden field for keys takes no text either (readOnlyInput), so opening the document or a tap
 * on it brings up no phone keyboard.
 *
 * The page holding the studio asks for it with an attribute on its root element, set before the
 * studio frame exists. The desktop app never sets it, and there all three gates stay open.
 */

import { shortcutKey } from '@seuoffice/ui/keyboard'

/** Module specifier the studio-read-only-* patches import; build-studio.mjs aliases it. */
export const READ_ONLY_MODULE = '@seuoffice/studio-read-only'

/** The attribute on the parent page's root element that asks for a read-only studio. */
export const READ_ONLY_ATTRIBUTE = 'data-studio-read-only'

/** Whether the page holding this window asked for a read-only studio. */
export function askedReadOnly(win) {
  try {
    return (
      win.parent !== win && win.parent.document.documentElement.hasAttribute(READ_ONLY_ATTRIBUTE)
    )
  } catch {
    // a parent on another origin did not ask
    return false
  }
}

/** Read once at start-up: the parent sets the attribute before the studio frame is made. */
export const STUDIO_READ_ONLY = globalThis.window !== undefined && askedReadOnly(globalThis.window)

/** Studio commands that leave the document as it is. */
const READING_COMMANDS = new Set([
  'edit:copy',
  'edit:select-all',
  'edit:find',
  'edit:find-again',
  'edit:goto',
  'file:print',
  'file:print-to-pdf',
  'file:about',
  'tool:options',
])

/**
 * Whether a read-only studio runs this command. The `view:` commands change the view (zoom,
 * marks), except the form-mode switch. The app plugins' `ext:` commands stay: the ones that read
 * (counts, marks, the app's file menu) need to run, and an edit among them stops at the next gates.
 */
export function readOnlyAllows(commandId) {
  if (READING_COMMANDS.has(commandId)) return true
  if (commandId.startsWith('view:')) return commandId !== 'view:form-mode'
  return commandId.startsWith('ext:')
}

/**
 * The engine document's calls that leave it as it is: reading, drawing, exporting, hit tests,
 * caret moves, the editor's own clipboard, undo captures, fonts, pagination and display settings,
 * and the binding's own `__` helpers. Every other call, including one a later engine adds, is
 * taken for a change.
 */
const READING_CALL =
  /^(?:__|get|render|export|hitTest|search|has|is[A-Z]|clipboard(?:Has|Is)|copy|measure|page(?:Count|Has)|navigate|moveVertical|logicalTo|textTo|fontMissing|fontSupports|ordinaryTextFont|canvasMetrics|collectCanvas|selectCanvas|capture|discard|saveSnapshot|snapshotCapacity|listCharts|findNearest|findNext|set(?:ActiveField|CaretPosition|Show|ClipEnabled|Dpi|FallbackFont|FontEnvironment|ObservedFontFallbacks|ExactFontInstance|Hangul2024Compat|AnnotateMetricFont|FileName)|set_|clear(?:ActiveField|Clipboard|ExactFontInstance|MetafileFonts|NativePuaFonts)|register|prepareNativeOtfFonts|buildFontEnvironment|(?:begin|step|flush|cancel)DeferredPagination|(?:begin|end)Batch|convertToEditable|free$|constructor$)/

export function isStudioReadCall(key) {
  return READING_CALL.test(key)
}

/**
 * Keys a reader moves and selects with, which the studio reads off its hidden field, with any
 * modifier: Shift extends the selection, Ctrl, Cmd or Alt move by word, line or document.
 */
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
/** With Ctrl or Cmd alone: select all, copy, find. */
const READING_CHORDS = new Set(['a', 'c', 'f'])

/** Whether a key press only reads the document: nothing a read-only studio refuses. */
export function readingKey(event) {
  if (event.isComposing) return false
  if (READING_KEYS.has(event.key)) return true
  if (event.altKey) return false
  return (event.ctrlKey || event.metaKey) && READING_CHORDS.has(shortcutKey(event))
}

/** Ctrl or Cmd with C */
function copyKey(event) {
  return (
    !event.isComposing &&
    !event.altKey &&
    (event.ctrlKey || event.metaKey) &&
    shortcutKey(event) === 'c'
  )
}

/** A control that takes its own keys: a field, a list, or editable content. */
function ownsKeys(target, win) {
  return (
    target instanceof win.HTMLElement &&
    (target.isContentEditable ||
      target.matches('input, textarea, select, [contenteditable]:not([contenteditable="false"])'))
  )
}

/**
 * The hidden field a read-only studio reads its keys from (studio-read-only-input). The studio
 * makes a text field (on iOS an editable block) and focuses it on opening and on nearly every press
 * in the page, which brings up a phone's keyboard though nothing can be typed. Here the field takes
 * no text and asks for no keyboard, and the studio's own calls focus it only while a mouse press
 * lasts: opening the document and a touch or pen tap leave focus where it was.
 *
 * A reader with a keyboard (no mouse at all, or a hardware keyboard after a tap) presses keys while
 * focus is on the page around the field: a tap gives focus to the page area (`surface`), which
 * takes no text. A reading key or a copy aimed at the page area or the body is handed to the
 * field, which takes focus for it, so moving, select all and copy work as they do after a click.
 * The field stays read-only, so a phone shows no keyboard for it.
 */
export function readOnlyInput(input, win, surface) {
  input.readOnly = true
  input.tabIndex = -1
  input.setAttribute('inputmode', 'none')
  const doc = input.ownerDocument
  const focus = input.focus.bind(input)
  // from a mouse press until the end of its turn: the studio focuses on mousedown, mouseup or click
  let mousePress = false
  let pressEnd = 0
  input.focus = (options) => {
    if (mousePress) focus(options)
  }
  win.addEventListener(
    'pointerdown',
    (event) => {
      win.clearTimeout(pressEnd)
      mousePress = event.pointerType === 'mouse'
      // a tap gives the page area focus, which takes no text: the frame then has the keys of a
      // hardware keyboard, which the handler below hands on
      if (!mousePress && event.target instanceof win.Node && surface.contains(event.target)) {
        surface.focus({ preventScroll: true })
      }
    },
    true,
  )
  const endPress = () => {
    win.clearTimeout(pressEnd)
    pressEnd = win.setTimeout(() => {
      mousePress = false
    }, 0)
  }
  win.addEventListener('pointerup', endPress, true)
  win.addEventListener('pointercancel', endPress, true)

  // a field, list or editable block the studio puts on the page keeps its keys and copies
  const onPage = (target) =>
    target !== input &&
    !ownsKeys(target, win) &&
    (target === doc.body ||
      target === doc.documentElement ||
      (target instanceof win.Node && surface.contains(target)))
  win.addEventListener(
    'keydown',
    (event) => {
      if (!onPage(event.target) || !readingKey(event)) return
      focus()
      const handed = new win.KeyboardEvent('keydown', {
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
      Object.defineProperty(handed, 'keyCode', { value: event.keyCode })
      // the studio's page-level key handlers would move a second time
      event.stopPropagation()
      input.dispatchEvent(handed)
      if (handed.defaultPrevented) event.preventDefault()
    },
    true,
  )
  // WebKit on Linux starts no copy from the keyboard while focus is on a field that takes no text.
  // A copy key the studio left alone copies here, through the copy event the studio fills (in the
  // key's own turn, where the page may still write the clipboard), and the browser's own copy is
  // held back so that event comes once.
  win.addEventListener('keydown', (event) => {
    if (event.target !== input || event.defaultPrevented || !copyKey(event)) return
    event.preventDefault()
    doc.execCommand('copy')
  })
  win.addEventListener(
    'copy',
    (event) => {
      if (!onPage(event.target) || !event.clipboardData) return
      const data = new win.DataTransfer()
      const handed = new win.ClipboardEvent('copy', {
        clipboardData: data,
        bubbles: true,
        cancelable: true,
      })
      event.stopPropagation()
      input.dispatchEvent(handed)
      if (!handed.defaultPrevented) return
      event.preventDefault()
      for (const type of data.types) event.clipboardData.setData(type, data.getData(type))
    },
    true,
  )
  return input
}

/** The engine document behind a guard that throws on every call that would change it. */
export function readOnlyDocument(doc) {
  const calls = Object.getPrototypeOf(doc)
  return new Proxy(doc, {
    get(target, key, receiver) {
      const value = Reflect.get(target, key, receiver)
      if (typeof key !== 'string' || typeof value !== 'function') return value
      if (!Object.hasOwn(calls, key) || isStudioReadCall(key)) return value
      return () => {
        throw new Error(`read-only document: ${key} would change it`)
      }
    },
  })
}
