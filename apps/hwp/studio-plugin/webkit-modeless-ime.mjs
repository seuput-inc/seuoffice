/**
 * macOS WebKit modeless Korean IME helper for rhwp-studio's hidden textarea.
 *
 * Apple's 2-Set Korean input method (com.apple.inputmethod.Korean.2SetKorean) runs modelessly on
 * WKWebView: on the first jamo it calls `insertText:` instead of `setMarkedText:`, firing `input`
 * (`inputType: "insertText"`, `isComposing: false`) with no `compositionstart`, and then inspects
 * `selectedRange` and the text before the caret. If the editor clears `textarea.value = ''` on that
 * first `input`, the IME sees its insertion did not stick and falls back to `setMarkedText:` on the
 * next key without the first jamo, splitting syllables (e.g. `한글` -> `ㅎㅏㄴ글`).
 *
 * Keeping the textarea value intact across a modeless Hangul run lets macOS Korean IME replace the
 * pending syllable in place via `insertReplacementText` (or transition into `compositionstart`),
 * while mirroring each live update into the document and recording a single undo command on commit.
 */

export const WEBKIT_MODELESS_IME_MODULE = '@seuoffice/studio-webkit-modeless-ime'

const SINGLE_HANGUL_JAMO = /^[\u3131-\u3163]$/
const TRAILING_HANGUL = /[\u3131-\u3163\uAC00-\uD7A3]$/

/** Whether an input event starts a modeless Hangul jamo insertion outside composition. */
export function isModelessHangulStart(text, inputType) {
  return inputType === 'insertText' && SINGLE_HANGUL_JAMO.test(text)
}

function currentAnchor(ih) {
  if (ih.cursor.isInHeaderFooter()) {
    return { ...ih.cursor.getPosition(), charOffset: ih.cursor.hfCharOffset }
  }
  if (ih.cursor.isInFootnote()) {
    return { ...ih.cursor.getPosition(), charOffset: ih.cursor.fnCharOffset }
  }
  return ih.prepareClickHereInputPosition?.() ?? ih.cursor.getPosition()
}

function currentOffset(ih) {
  if (ih.cursor.isInHeaderFooter()) return ih.cursor.hfCharOffset
  if (ih.cursor.isInFootnote()) return ih.cursor.fnCharOffset
  return ih.cursor.getPosition().charOffset
}

function moveCaret(ih, anchor, offset) {
  if (ih.cursor.isInHeaderFooter()) {
    ih.cursor.setHfCursorPosition(ih.cursor.hfParaIdx, offset)
  } else if (ih.cursor.isInFootnote()) {
    ih.cursor.setFnCursorPosition(ih.cursor.fnInnerParaIdx, offset)
  } else {
    ih.cursor.moveTo({ ...anchor, charOffset: offset })
  }
}

function sameLocation(a, b) {
  return (
    a.sectionIndex === b.sectionIndex &&
    a.paragraphIndex === b.paragraphIndex &&
    a.parentParaIndex === b.parentParaIndex &&
    a.controlIndex === b.controlIndex &&
    a.cellIndex === b.cellIndex &&
    a.cellParaIndex === b.cellParaIndex &&
    a.isTextBox === b.isTextBox
  )
}

function detachListeners(state) {
  for (const off of state.listeners.splice(0)) off()
}

/**
 * Finalizes an active modeless Hangul session: removes boundary listeners, clears the textarea,
 * and records the already-inserted text in the editor's undo history.
 */
export function commitWebKitModelessIme(ih, createCommand) {
  const state = ih._webkitModelessIme
  if (!state) return
  detachListeners(state)
  ih._webkitModelessIme = null
  ih.textarea.value = ''
  ih.resetRawTextMutationEffects?.()

  if (state.length <= 0) return
  const text = state.text
  if (!text) return
  const factory = createCommand ?? state.createCommand
  if (typeof factory !== 'function') return

  if (state.mode === 'headerFooter') {
    const command = factory('headerFooter', state.anchor, text, ih)
    if (command) ih.executeOperation({ kind: 'record', command })
    return
  }
  if (state.mode === 'footnote') {
    const command = factory('footnote', state.anchor, text, ih)
    if (command) ih.executeOperation({ kind: 'record', command })
    return
  }
  const insertedText = ih.getTextAt?.(state.anchor, state.length) || text
  if (!insertedText) return
  const command = factory('body', state.anchor, insertedText, ih)
  if (command) ih.executeOperation({ kind: 'record', command })
}

function attachListeners(ih, state) {
  const field = ih.textarea
  const doc = field?.ownerDocument
  const win = doc?.defaultView
  const add = (target, type, handler, capture = false) => {
    if (!target?.addEventListener) return
    target.addEventListener(type, handler, capture)
    state.listeners.push(() => target.removeEventListener(type, handler, capture))
  }
  const finish = () => commitWebKitModelessIme(ih)
  add(field, 'blur', finish)
  add(
    field,
    'keydown',
    (e) => {
      if (e.isComposing || e.keyCode === 229) return
      finish()
    },
    true,
  )
  add(field, 'paste', finish, true)
  add(field, 'cut', finish, true)
  add(doc, 'mousedown', finish, true)
  add(doc, 'pointerdown', finish, true)
  add(win, 'blur', finish)
}

/**
 * If macOS transitions from an active modeless Hangul insertion into explicit `setMarkedText:`
 * (`compositionstart`), hand off the tracked anchor and length so the first jamo is replaced
 * cleanly instead of being left orphaned before the composition.
 */
export function adoptWebKitModelessComposition(ih) {
  const state = ih._webkitModelessIme
  if (!state) return false
  detachListeners(state)
  ih._webkitModelessIme = null

  ih.isComposing = true
  ih.compositionAnchor = state.anchor
  ih.compositionLength = state.length
  ih.compositionBodyLogical = false
  ih.headerFooterSelectionComposition = false
  ih._compositionCovered = ''
  ih._compositionFragment = null
  ih._lastCompositionText = state.text
  return true
}

/**
 * Handles a non-composing `input` event that starts or continues a macOS WebKit modeless Hangul
 * sequence. Returns `true` when handled so `onInput` does not clear `textarea.value`.
 */
export function handleWebKitModelessInput(ih, e, text, charCount, createCommand) {
  const inputType = e?.inputType
  let state = ih._webkitModelessIme

  if (state) {
    // If an external command moved the caret or switched submode, commit the old span first.
    const mode = ih.cursor.isInHeaderFooter()
      ? 'headerFooter'
      : ih.cursor.isInFootnote()
        ? 'footnote'
        : 'body'
    const expectedOffset = state.anchor.charOffset + state.length
    const pos = ih.cursor.getPosition()
    const drifted =
      mode !== state.mode ||
      currentOffset(ih) !== expectedOffset ||
      (mode === 'body' && !sameLocation(pos, state.anchor))
    if (drifted || inputType === 'insertFromPaste' || inputType === 'insertFromDrop') {
      commitWebKitModelessIme(ih, createCommand)
      state = null
    }
  }

  if (!state) {
    // Let rhwp-studio's ghost-input guard absorb a duplicate input right after compositionend.
    if (ih._lastComposedText && text === ih._lastComposedText) return false
    if (!isModelessHangulStart(text, inputType)) return false
    // Overwrite mode and header/footer selections use specialized composition paths; leave them alone.
    if (ih.insertMode === false) return false
    if (ih.cursor.isInHeaderFooter() && ih.getNonEmptyHeaderFooterSelection?.()) return false
    if (!ih.cursor.isInHeaderFooter() && ih.cursor.hasSelection?.()) {
      if (ih.canDeleteSelectionInFormMode?.() === false) {
        ih.textarea.value = ''
        return true
      }
      ih.deleteSelection()
    }
    const anchor = currentAnchor(ih)
    if (ih.canInsertTextInFormMode?.(anchor) === false) {
      ih.textarea.value = ''
      return true
    }
    const mode = ih.cursor.isInHeaderFooter()
      ? 'headerFooter'
      : ih.cursor.isInFootnote()
        ? 'footnote'
        : 'body'
    state = {
      anchor,
      length: 0,
      text: '',
      mode,
      beforePageIndex: ih.cursor.getRect?.()?.pageIndex,
      createCommand,
      listeners: [],
    }
    ih._webkitModelessIme = state
    attachListeners(ih, state)
  }

  if (ih.canInsertTextInFormMode?.(state.anchor) === false) {
    commitWebKitModelessIme(ih, createCommand)
    return true
  }

  ih.resetRawTextMutationEffects?.()
  try {
    ih.replaceTextAtRaw(state.anchor, state.length, text)
  } catch {
    detachListeners(state)
    ih._webkitModelessIme = null
    ih.textarea.value = ''
    return true
  }
  const nextLength = charCount(text)
  state.length = nextLength
  state.text = text

  const boundaryHandled = ih.consumeRawTextMutationBeforeCursor?.() ?? false
  const newOffset = state.anchor.charOffset + nextLength
  moveCaret(ih, state.anchor, newOffset)

  const afterPos = ih.cursor.getPosition()
  const afterPageIndex = ih.cursor.getRect?.()?.pageIndex
  ih.afterTextInputEdit(
    state.anchor,
    afterPos,
    {
      insertedText: text,
      beforePageIndex: state.beforePageIndex,
      afterPageIndex,
    },
    boundaryHandled,
  )

  if (nextLength === 0) {
    detachListeners(state)
    ih._webkitModelessIme = null
    ih.textarea.value = ''
    return true
  }

  if (!TRAILING_HANGUL.test(text)) {
    commitWebKitModelessIme(ih, createCommand)
  }
  return true
}
