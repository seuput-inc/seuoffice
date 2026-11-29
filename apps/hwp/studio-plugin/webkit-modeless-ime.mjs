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
 * while mirroring each live update into the document and recording a single undo entry on commit.
 * Selection replacements use a pre-delete WASM snapshot with `deleteSelection({ deferRecord: true })`
 * so the whole delete + composition commits as one atomic undo entry and any failure or refusal
 * restores the document without touching the existing undo or redo stacks.
 */

export const WEBKIT_MODELESS_IME_MODULE = '@seuoffice/studio-webkit-modeless-ime'

const SINGLE_HANGUL_JAMO = /^[\u3131-\u3163]$/
const TRAILING_HANGUL = /[\u3131-\u3163\uAC00-\uD7A3]$/

/**
 * Whether the runtime is desktop macOS WebKit (Safari / WKWebView, excluding iOS/iPadOS and
 * Chromium/WebView2/Electron/Firefox engines).
 */
export function isMacWebKit(nav = globalThis.navigator) {
  if (!nav) return false
  const ua = typeof nav.userAgent === 'string' ? nav.userAgent : ''
  const platform = typeof nav.platform === 'string' ? nav.platform : ''
  const isIOS =
    /iPad|iPhone|iPod/.test(ua) || (platform === 'MacIntel' && (nav.maxTouchPoints ?? 0) > 1)
  if (isIOS) return false
  const isMac = /Macintosh|Mac OS X/.test(ua) || /Mac/i.test(platform)
  if (!isMac) return false
  const isWebKit = /AppleWebKit/.test(ua)
  const isNonWebKit = /Chrome|Chromium|CriOS|Edg|EdgA|EdgiOS|OPR|Firefox|FxiOS|Electron/.test(ua)
  return isWebKit && !isNonWebKit
}

/** Whether an input event starts a modeless Hangul jamo insertion outside composition. */
export function isModelessHangulStart(text, inputType) {
  return inputType === 'insertText' && SINGLE_HANGUL_JAMO.test(text)
}

function navigatorOf(ih) {
  return ih?.textarea?.ownerDocument?.defaultView?.navigator ?? globalThis.navigator
}

function canSnapshot(ih) {
  return (
    typeof ih?.wasm?.saveSnapshot === 'function' &&
    typeof ih?.wasm?.restoreSnapshot === 'function' &&
    typeof ih?.wasm?.discardSnapshot === 'function'
  )
}

function currentMode(ih) {
  if (ih.cursor.isInHeaderFooter()) return 'headerFooter'
  if (ih.cursor.isInFootnote()) return 'footnote'
  return 'body'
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

function snapshotHeaderFooterTarget(ih) {
  return {
    target: {
      sectionIdx: ih.cursor.hfSectionIdx,
      isHeader: ih.cursor.headerFooterMode === 'header',
      applyTo: ih.cursor.hfApplyTo,
      previewPage: ih.cursor.hfPreviewPage,
    },
    paraIdx: ih.cursor.hfParaIdx,
  }
}

function snapshotFootnoteTarget(ih) {
  return {
    target: {
      sectionIdx: ih.cursor.fnSectionIdx,
      paraIdx: ih.cursor.fnParaIdx,
      controlIdx: ih.cursor.fnControlIdx,
      footnoteIndex: ih.cursor.fnFootnoteIndex,
      pageNum: ih.cursor.fnPageNum,
    },
    innerParaIdx: ih.cursor.fnInnerParaIdx,
  }
}

function isBodyLogicalAnchor(ih, mode, anchor) {
  return (
    mode === 'body' &&
    anchor.parentParaIndex === undefined &&
    !anchor.isTextBox &&
    typeof ih.wasm?.getParagraphLength === 'function' &&
    typeof ih.wasm?.getLogicalLength === 'function' &&
    anchor.charOffset > ih.wasm.getParagraphLength(anchor.sectionIndex, anchor.paragraphIndex) &&
    anchor.charOffset >= ih.wasm.getLogicalLength(anchor.sectionIndex, anchor.paragraphIndex)
  )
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

function sameHeaderFooterTarget(ih, hfTarget) {
  if (!hfTarget) return false
  return (
    ih.cursor.hfSectionIdx === hfTarget.target.sectionIdx &&
    (ih.cursor.headerFooterMode === 'header') === hfTarget.target.isHeader &&
    ih.cursor.hfApplyTo === hfTarget.target.applyTo &&
    ih.cursor.hfParaIdx === hfTarget.paraIdx
  )
}

function sameFootnoteTarget(ih, fnTarget) {
  if (!fnTarget) return false
  return (
    ih.cursor.fnSectionIdx === fnTarget.target.sectionIdx &&
    ih.cursor.fnParaIdx === fnTarget.target.paraIdx &&
    ih.cursor.fnControlIdx === fnTarget.target.controlIdx &&
    ih.cursor.fnFootnoteIndex === fnTarget.target.footnoteIndex &&
    ih.cursor.fnInnerParaIdx === fnTarget.innerParaIdx
  )
}

function detachListeners(state) {
  for (const off of state.listeners.splice(0)) off()
}

function discardFragment(ih, fragmentId) {
  if (fragmentId !== null && fragmentId !== undefined) {
    ih.wasm?.discardDeleteFragment?.(fragmentId)
  }
}

function restorePreSelectionState(ih, beforeSnapshotId, cursorBefore, selectionBefore) {
  if (beforeSnapshotId !== null && beforeSnapshotId !== undefined) {
    try {
      ih.wasm.restoreSnapshot(beforeSnapshotId)
    } finally {
      ih.wasm.discardSnapshot(beforeSnapshotId)
    }
  }
  if (cursorBefore) {
    ih.cursor.moveTo({ ...cursorBefore })
  }
  if (selectionBefore?.start && selectionBefore?.end) {
    ih.cursor.selectRange?.(
      { ...selectionBefore.start },
      { ...selectionBefore.end },
      selectionBefore.blockPhase ?? null,
    )
  }
  ih.afterEdit?.()
}

/**
 * Single-entry snapshot EditCommand matching rhwp-studio's SnapshotCommand contract
 * (lazy after-snapshot on undo, single snapshot slot while on undo stack, clean discard).
 */
class PreCapturedSnapshotCommand {
  constructor(operationType, beforeId, cursorBefore, cursorAfter, undoSelection = null) {
    this.type = `snapshot:${operationType}`
    this.timestamp = Date.now()
    this.beforeId = beforeId
    this.afterId = null
    this.redoUnavailable = false
    this.cursorBefore = { ...cursorBefore }
    this.cursorAfter = { ...cursorAfter }
    this.undoSelection =
      undoSelection?.start && undoSelection?.end
        ? {
            start: { ...undoSelection.start },
            end: { ...undoSelection.end },
            blockPhase: undoSelection.blockPhase ?? null,
          }
        : null
  }

  selectionBefore() {
    if (!this.undoSelection) return null
    return {
      start: { ...this.undoSelection.start },
      end: { ...this.undoSelection.end },
      blockPhase: this.undoSelection.blockPhase,
    }
  }

  execute(wasm) {
    if (this.redoUnavailable || this.afterId === null) {
      throw new Error(`${this.type} redo unavailable: after snapshot was not saved on undo`)
    }
    wasm.restoreSnapshot(this.afterId)
    wasm.discardSnapshot(this.afterId)
    this.afterId = null
    return { ...this.cursorAfter }
  }

  undo(wasm) {
    if (this.afterId === null && !this.redoUnavailable) {
      try {
        this.afterId = wasm.saveSnapshot()
      } catch {
        this.redoUnavailable = true
      }
    }
    if (this.beforeId !== null) {
      wasm.restoreSnapshot(this.beforeId)
    }
    return { ...this.cursorBefore }
  }

  mergeWith() {
    return null
  }

  snapshotResourceCount() {
    return (this.beforeId !== null ? 1 : 0) + (this.afterId !== null ? 1 : 0)
  }

  discard(wasm) {
    if (this.beforeId !== null) {
      wasm.discardSnapshot(this.beforeId)
      this.beforeId = null
    }
    if (this.afterId !== null) {
      wasm.discardSnapshot(this.afterId)
      this.afterId = null
    }
  }
}

/**
 * Finalizes an active modeless Hangul session: removes boundary listeners, clears the textarea,
 * and records a single undo entry (one PreCapturedSnapshotCommand when replacing a selection,
 * or one text insert command otherwise) using the start-time target.
 */
export function commitWebKitModelessIme(ih, createCommand) {
  const state = ih._webkitModelessIme
  if (!state) return
  detachListeners(state)
  ih._webkitModelessIme = null
  ih.textarea.value = ''
  ih.resetRawTextMutationEffects?.()

  if (state.beforeSnapshotId !== null) {
    discardFragment(ih, state.fragmentId)
    const cursorAfter = {
      ...state.anchor,
      charOffset: state.anchor.charOffset + state.length,
    }
    const command = new PreCapturedSnapshotCommand(
      'webkitModelessReplaceSelection',
      state.beforeSnapshotId,
      state.cursorBefore,
      cursorAfter,
      state.selectionBefore,
    )
    ih.executeOperation({ kind: 'record', command })
    return
  }

  const meta = {
    hfTarget: state.hfTarget,
    fnTarget: state.fnTarget,
    bodyLogical: state.bodyLogical,
    fragmentId: state.fragmentId,
  }

  if (state.length <= 0) {
    discardFragment(ih, state.fragmentId)
    return
  }
  const text = state.text
  if (!text) {
    discardFragment(ih, state.fragmentId)
    return
  }
  const factory = createCommand ?? state.createCommand
  if (typeof factory !== 'function') {
    discardFragment(ih, state.fragmentId)
    return
  }

  if (state.mode === 'headerFooter') {
    const command = factory('headerFooter', state.anchor, text, ih, meta)
    if (command) ih.executeOperation({ kind: 'record', command })
    return
  }
  if (state.mode === 'footnote') {
    const command = factory('footnote', state.anchor, text, ih, meta)
    if (command) ih.executeOperation({ kind: 'record', command })
    return
  }

  const textAnchor =
    state.bodyLogical && typeof ih.wasm?.logicalToTextOffset === 'function'
      ? {
          ...state.anchor,
          charOffset: ih.wasm.logicalToTextOffset(
            state.anchor.sectionIndex,
            state.anchor.paragraphIndex,
            state.anchor.charOffset,
          ),
        }
      : state.anchor
  const insertedText = ih.getTextAt?.(textAnchor, state.length) || text
  if (!insertedText) {
    discardFragment(ih, state.fragmentId)
    return
  }
  const command = factory('body', state.anchor, insertedText, ih, meta)
  if (command) ih.executeOperation({ kind: 'record', command })
  else discardFragment(ih, state.fragmentId)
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
 * (`compositionstart`), hand off the tracked anchor, logical-offset mode, selection snapshot,
 * and length so the first jamo is replaced cleanly as one undo entry.
 */
export function adoptWebKitModelessComposition(ih) {
  const state = ih._webkitModelessIme
  if (!state) return false
  detachListeners(state)
  ih._webkitModelessIme = null

  ih.isComposing = true
  ih.compositionAnchor = state.anchor
  ih.compositionLength = state.length
  ih.compositionBodyLogical = state.bodyLogical
  ih.headerFooterSelectionComposition = false
  ih._compositionCovered = ''
  ih._compositionFragment = state.fragmentId
  ih._lastCompositionText = state.text
  ih._webkitModelessSnapshot =
    state.beforeSnapshotId !== null
      ? {
          beforeSnapshotId: state.beforeSnapshotId,
          cursorBefore: state.cursorBefore,
          selectionBefore: state.selectionBefore,
        }
      : null
  return true
}

/**
 * Completes a selection-replacement snapshot that was handed off from modeless input into
 * explicit `compositionstart` -> `compositionend`, recording one single undo entry.
 */
export function finishWebKitModelessComposition(ih, anchor, finalLength, fragmentId) {
  const snap = ih._webkitModelessSnapshot
  if (!snap) return false
  ih._webkitModelessSnapshot = null
  discardFragment(ih, fragmentId)
  const cursorAfter = anchor
    ? { ...anchor, charOffset: anchor.charOffset + Math.max(0, finalLength) }
    : { ...ih.cursor.getPosition() }
  const command = new PreCapturedSnapshotCommand(
    'webkitModelessReplaceSelection',
    snap.beforeSnapshotId,
    snap.cursorBefore,
    cursorAfter,
    snap.selectionBefore,
  )
  ih.executeOperation({ kind: 'record', command })
  return true
}

function runReplaceTextAtRaw(ih, state, text) {
  if (!state.bodyLogical) {
    ih.replaceTextAtRaw(state.anchor, state.length, text)
    return
  }
  const prevComposing = ih.isComposing
  const prevBodyLogical = ih.compositionBodyLogical
  const prevFragment = ih._compositionFragment
  ih.isComposing = true
  ih.compositionBodyLogical = true
  ih._compositionFragment = state.fragmentId
  try {
    ih.replaceTextAtRaw(state.anchor, state.length, text)
    state.fragmentId = ih._compositionFragment ?? state.fragmentId
  } finally {
    ih.isComposing = prevComposing
    ih.compositionBodyLogical = prevBodyLogical
    ih._compositionFragment = prevFragment
  }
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
    const mode = currentMode(ih)
    const expectedOffset = state.anchor.charOffset + state.length
    const pos = ih.cursor.getPosition()
    const drifted =
      mode !== state.mode ||
      currentOffset(ih) !== expectedOffset ||
      (mode === 'body' && !sameLocation(pos, state.anchor)) ||
      (mode === 'headerFooter' && !sameHeaderFooterTarget(ih, state.hfTarget)) ||
      (mode === 'footnote' && !sameFootnoteTarget(ih, state.fnTarget))
    if (drifted || inputType === 'insertFromPaste' || inputType === 'insertFromDrop') {
      commitWebKitModelessIme(ih, createCommand)
      state = null
    }
  }

  if (!state) {
    if (!isMacWebKit(navigatorOf(ih))) return false
    // Let rhwp-studio's ghost-input guard absorb a duplicate input right after compositionend.
    if (ih._lastComposedText && text === ih._lastComposedText) return false
    if (!isModelessHangulStart(text, inputType)) return false
    // Overwrite mode and submode selections use specialized composition paths; leave them alone.
    if (ih.insertMode === false) return false
    const initialMode = currentMode(ih)
    if (initialMode === 'headerFooter' && ih.getNonEmptyHeaderFooterSelection?.()) return false
    if (initialMode !== 'body' && ih.cursor.hasSelection?.()) return false

    let beforeSnapshotId = null
    let cursorBefore = null
    let selectionBefore = null

    if (initialMode === 'body' && ih.cursor.hasSelection?.()) {
      // Atomic single-entry selection replacement requires WASM snapshot support.
      if (!canSnapshot(ih)) return false
      if (ih.canDeleteSelectionInFormMode?.() === false) {
        ih.textarea.value = ''
        return true
      }
      // Verify the insertion target before deleting the selection so a form-mode refusal never
      // mutates the document or undo/redo history.
      const ordered = ih.cursor.getSelectionOrdered?.()
      const prospective = ordered?.start ?? currentAnchor(ih)
      if (ih.canInsertTextInFormMode?.(prospective) === false) {
        ih.textarea.value = ''
        return true
      }
      const rawSel = ih.cursor.getSelection?.()
      cursorBefore = { ...ih.cursor.getPosition() }
      const selStart = ordered?.start ?? rawSel?.anchor
      const selEnd = ordered?.end ?? rawSel?.focus
      selectionBefore =
        selStart && selEnd
          ? {
              start: { ...selStart },
              end: { ...selEnd },
              blockPhase: ih.cursor.blockSelectionPhase?.() ?? null,
            }
          : null
      try {
        beforeSnapshotId = ih.wasm.saveSnapshot()
      } catch {
        // Consume the input rather than falling through into rhwp-studio's non-atomic
        // deleteSelection() + InsertTextCommand path when snapshot capture fails.
        ih.textarea.value = ''
        return true
      }
      try {
        ih.deleteSelection({ deferRecord: true })
      } catch {
        restorePreSelectionState(ih, beforeSnapshotId, cursorBefore, selectionBefore)
        ih.textarea.value = ''
        return true
      }
    }

    const anchor = currentAnchor(ih)
    if (ih.canInsertTextInFormMode?.(anchor) === false) {
      if (beforeSnapshotId !== null) {
        restorePreSelectionState(ih, beforeSnapshotId, cursorBefore, selectionBefore)
      }
      ih.textarea.value = ''
      return true
    }

    const mode = currentMode(ih)
    state = {
      anchor,
      length: 0,
      text: '',
      mode,
      hfTarget: mode === 'headerFooter' ? snapshotHeaderFooterTarget(ih) : null,
      fnTarget: mode === 'footnote' ? snapshotFootnoteTarget(ih) : null,
      bodyLogical: isBodyLogicalAnchor(ih, mode, anchor),
      fragmentId: null,
      beforeSnapshotId,
      cursorBefore,
      selectionBefore,
      beforePageIndex: ih.cursor.getRect?.()?.pageIndex,
      createCommand,
      listeners: [],
    }
    ih._webkitModelessIme = state
    attachListeners(ih, state)
  }

  if (
    ih.canInsertTextInFormMode?.(state.anchor) === false ||
    (state.length > 0 && ih.canDeleteTextInFormMode?.(state.anchor, state.length) === false)
  ) {
    if (state.length > 0) {
      // Preserve the previous composition without mutating undo/redo stacks on refusal.
      ih.textarea.value = state.text
      moveCaret(ih, state.anchor, state.anchor.charOffset + state.length)
    } else {
      detachListeners(state)
      ih._webkitModelessIme = null
      discardFragment(ih, state.fragmentId)
      if (state.beforeSnapshotId !== null) {
        restorePreSelectionState(
          ih,
          state.beforeSnapshotId,
          state.cursorBefore,
          state.selectionBefore,
        )
      }
      ih.textarea.value = ''
    }
    return true
  }

  // Capture a pre-step snapshot inside the guarded block so both snapshot allocation failure and
  // non-atomic submode replace failures (header/footer/footnote delete then insert) roll back
  // completely without touching undo/redo history or stranding a deferred selection delete.
  let stepSnapshotId = null
  ih.resetRawTextMutationEffects?.()
  try {
    stepSnapshotId = canSnapshot(ih) ? ih.wasm.saveSnapshot() : null
    runReplaceTextAtRaw(ih, state, text)
    if (stepSnapshotId !== null) ih.wasm.discardSnapshot(stepSnapshotId)
  } catch {
    if (stepSnapshotId !== null) {
      try {
        ih.wasm.restoreSnapshot(stepSnapshotId)
      } finally {
        ih.wasm.discardSnapshot(stepSnapshotId)
      }
    }
    if (state.length > 0) {
      // Previous composition is restored in the document; keep tracking it so normal commit
      // records it without corrupting existing undo/redo stacks on the failed step.
      ih.textarea.value = state.text
      moveCaret(ih, state.anchor, state.anchor.charOffset + state.length)
      ih.afterEdit?.()
    } else {
      detachListeners(state)
      ih._webkitModelessIme = null
      discardFragment(ih, state.fragmentId)
      if (state.beforeSnapshotId !== null) {
        restorePreSelectionState(
          ih,
          state.beforeSnapshotId,
          state.cursorBefore,
          state.selectionBefore,
        )
      }
      ih.textarea.value = ''
    }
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
    if (state.beforeSnapshotId !== null) {
      commitWebKitModelessIme(ih, createCommand)
    } else {
      detachListeners(state)
      ih._webkitModelessIme = null
      discardFragment(ih, state.fragmentId)
      ih.textarea.value = ''
    }
    return true
  }

  if (!TRAILING_HANGUL.test(text)) {
    commitWebKitModelessIme(ih, createCommand)
  }
  return true
}
