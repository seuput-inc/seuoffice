import { describe, expect, it, vi } from 'vitest'
import {
  adoptWebKitModelessComposition,
  commitWebKitModelessIme,
  finishWebKitModelessComposition,
  handleWebKitModelessInput,
  isMacWebKit,
  isModelessHangulStart,
  type WebKitModelessCommitMeta,
} from '../studio-plugin/webkit-modeless-ime.mjs'

const MAC_WKWEBVIEW_NAV = {
  userAgent:
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)',
  platform: 'MacIntel',
  maxTouchPoints: 0,
}

const WIN_WEBVIEW2_NAV = {
  userAgent:
    'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0',
  platform: 'Win32',
  maxTouchPoints: 0,
}

const MAC_CHROME_NAV = {
  userAgent:
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36',
  platform: 'MacIntel',
  maxTouchPoints: 0,
}

interface ListenerMap {
  [type: string]: Set<(event: any) => void>
}

interface EditCommandLike {
  type: string
  execute(wasm: any): any
  undo(wasm: any): any
  mergeWith?(other: EditCommandLike): EditCommandLike | null
  discard?(wasm: any): void
  snapshotResourceCount?(): number
  mode?: string
  anchor?: any
  text?: string
  meta?: WebKitModelessCommitMeta
}

/** Faithful model of rhwp-studio's CommandHistory (history.ts). */
class RhwpHistoryModel {
  undoStack: EditCommandLike[] = []
  redoStack: EditCommandLike[] = []

  recoveryCheckpoint() {
    const undo = [...this.undoStack]
    const redo = [...this.redoStack]
    return () =>
      undo.length === this.undoStack.length &&
      redo.length === this.redoStack.length &&
      undo.every((entry, i) => entry === this.undoStack[i]) &&
      redo.every((entry, i) => entry === this.redoStack[i])
  }

  private clearRedo(wasm: any) {
    for (const cmd of this.redoStack) cmd.discard?.(wasm)
    this.redoStack = []
  }

  execute(command: EditCommandLike, wasm: any) {
    const pos = command.execute(wasm)
    this.undoStack.push(command)
    this.clearRedo(wasm)
    return pos
  }

  recordWithoutExecute(command: EditCommandLike, wasm: any) {
    this.undoStack.push(command)
    this.clearRedo(wasm)
  }

  undo(wasm: any) {
    const cmd = this.undoStack[this.undoStack.length - 1]
    if (!cmd) return null
    const pos = cmd.undo(wasm)
    this.undoStack.pop()
    this.redoStack.push(cmd)
    return pos
  }

  redo(wasm: any) {
    const cmd = this.redoStack[this.redoStack.length - 1]
    if (!cmd) return null
    const pos = cmd.execute(wasm)
    this.redoStack.pop()
    this.undoStack.push(cmd)
    return pos
  }

  peekRedoTop() {
    return this.redoStack[this.redoStack.length - 1] ?? null
  }
}

function makeTarget() {
  const listeners: ListenerMap = {}
  return {
    listeners,
    addEventListener(type: string, fn: (event: any) => void) {
      ;(listeners[type] ??= new Set()).add(fn)
    },
    removeEventListener(type: string, fn: (event: any) => void) {
      listeners[type]?.delete(fn)
    },
    dispatch(type: string, event: Record<string, unknown> = {}) {
      for (const fn of [...(listeners[type] ?? [])]) fn(event)
    },
  }
}

function makeHandler(
  initialText = '',
  opts: {
    navigator?: Partial<Navigator>
    selection?: { startOffset: number; endOffset: number; blockPhase?: number | null } | null
    canInsert?: (pos: any) => boolean
    canDeleteSelection?: () => boolean
    replaceHook?: (anchor: any, count: number, text: string, ih: any) => void
    saveSnapshotHook?: (callCount: number) => void
    insertHeaderFooterHook?: (text: string) => void
    insertFootnoteHook?: (text: string) => void
    headerFooter?: {
      sectionIdx: number
      mode: 'header' | 'footer'
      applyTo: string
      previewPage: number
      paraIdx: number
      charOffset: number
      initialText?: string
    }
    footnote?: {
      sectionIdx: number
      paraIdx: number
      controlIdx: number
      footnoteIndex: number
      pageNum: number
      innerParaIdx: number
      charOffset: number
      initialText?: string
    }
    logical?: {
      charOffset: number
      paragraphLength: number
      logicalLength: number
      textOffset: number
      fragmentId?: number
    }
    seedRedo?: boolean
  } = {},
) {
  const docState = {
    body: initialText,
    headerFooter: opts.headerFooter?.initialText ?? '',
    footnote: opts.footnote?.initialText ?? '',
  }
  let caret = opts.logical?.charOffset ?? 0
  let selection = opts.selection
    ? {
        anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: opts.selection.startOffset },
        focus: { sectionIndex: 0, paragraphIndex: 0, charOffset: opts.selection.endOffset },
        blockPhase: opts.selection.blockPhase ?? null,
      }
    : null

  let nextSnapId = 1
  const snapshots = new Map<number, { body: string; headerFooter: string; footnote: string }>()
  const history = new RhwpHistoryModel()

  const win = { ...makeTarget(), navigator: opts.navigator ?? MAC_WKWEBVIEW_NAV }
  const doc = { ...makeTarget(), defaultView: win }
  const textarea = { ...makeTarget(), value: '', ownerDocument: doc }
  const recorded: EditCommandLike[] = []
  const edits: string[] = []
  let inHeaderFooter = Boolean(opts.headerFooter)
  let inFootnote = Boolean(opts.footnote)

  let saveSnapshotCalls = 0
  const wasm: any = {
    saveSnapshot: () => {
      saveSnapshotCalls++
      opts.saveSnapshotHook?.(saveSnapshotCalls)
      const id = nextSnapId++
      snapshots.set(id, { ...docState })
      return id
    },
    restoreSnapshot: (id: number) => {
      const snap = snapshots.get(id)
      if (!snap) throw new Error(`missing snapshot ${id}`)
      docState.body = snap.body
      docState.headerFooter = snap.headerFooter
      docState.footnote = snap.footnote
    },
    discardSnapshot: (id: number) => {
      snapshots.delete(id)
    },
    deleteTextInHeaderFooter: (
      _sec: number,
      _isHeader: boolean,
      _applyTo: unknown,
      _para: number,
      offset: number,
      count: number,
    ) => {
      const chars = [...docState.headerFooter]
      chars.splice(offset, count)
      docState.headerFooter = chars.join('')
    },
    insertTextInHeaderFooter: (
      _sec: number,
      _isHeader: boolean,
      _applyTo: unknown,
      _para: number,
      offset: number,
      text: string,
    ) => {
      opts.insertHeaderFooterHook?.(text)
      const chars = [...docState.headerFooter]
      chars.splice(offset, 0, ...text)
      docState.headerFooter = chars.join('')
    },
    deleteTextInFootnote: (
      _sec: number,
      _para: number,
      _ci: number,
      _innerPara: number,
      offset: number,
      count: number,
    ) => {
      const chars = [...docState.footnote]
      chars.splice(offset, count)
      docState.footnote = chars.join('')
    },
    insertTextInFootnote: (
      _sec: number,
      _para: number,
      _ci: number,
      _innerPara: number,
      offset: number,
      text: string,
    ) => {
      opts.insertFootnoteHook?.(text)
      const chars = [...docState.footnote]
      chars.splice(offset, 0, ...text)
      docState.footnote = chars.join('')
    },
    discardDeleteFragment: vi.fn(),
    ...(opts.logical
      ? {
          getParagraphLength: () => opts.logical!.paragraphLength,
          getLogicalLength: () => opts.logical!.logicalLength,
          logicalToTextOffset: () => opts.logical!.textOffset,
        }
      : {}),
  }

  if (opts.seedRedo) {
    const existingUndo: EditCommandLike = {
      type: 'existing:undo',
      execute: () => ({ sectionIndex: 0, paragraphIndex: 0, charOffset: 0 }),
      undo: () => ({ sectionIndex: 0, paragraphIndex: 0, charOffset: 0 }),
    }
    const existingRedo: EditCommandLike = {
      type: 'existing:redo',
      execute: () => ({ sectionIndex: 0, paragraphIndex: 0, charOffset: 0 }),
      undo: () => ({ sectionIndex: 0, paragraphIndex: 0, charOffset: 0 }),
    }
    history.undoStack.push(existingUndo)
    history.redoStack.push(existingRedo)
  }

  const cursor: any = {
    isInHeaderFooter: () => inHeaderFooter,
    isInFootnote: () => inFootnote,
    hasSelection: () => selection !== null,
    getSelection: () =>
      selection ? { anchor: { ...selection.anchor }, focus: { ...selection.focus } } : null,
    getSelectionOrdered: () => {
      if (!selection) return null
      const a = selection.anchor
      const b = selection.focus
      return a.charOffset <= b.charOffset
        ? { start: { ...a }, end: { ...b } }
        : { start: { ...b }, end: { ...a } }
    },
    blockSelectionPhase: () => selection?.blockPhase ?? null,
    selectRange: (start: any, end: any, blockPhase: number | null = null) => {
      selection = { anchor: { ...start }, focus: { ...end }, blockPhase }
      caret = end.charOffset
      return true
    },
    clearSelection: () => {
      selection = null
    },
    getPosition: () => ({ sectionIndex: 0, paragraphIndex: 0, charOffset: caret }),
    getRect: () => ({ pageIndex: 0 }),
    moveTo: (pos: { charOffset: number }) => {
      caret = pos.charOffset
    },
    hfSectionIdx: opts.headerFooter?.sectionIdx ?? 0,
    headerFooterMode: opts.headerFooter?.mode ?? 'header',
    hfApplyTo: opts.headerFooter?.applyTo ?? 'both',
    hfPreviewPage: opts.headerFooter?.previewPage ?? 0,
    hfParaIdx: opts.headerFooter?.paraIdx ?? 0,
    hfCharOffset: opts.headerFooter?.charOffset ?? 0,
    setHfCursorPosition: (paraIdx: number, offset: number) => {
      cursor.hfParaIdx = paraIdx
      cursor.hfCharOffset = offset
    },
    fnSectionIdx: opts.footnote?.sectionIdx ?? 0,
    fnParaIdx: opts.footnote?.paraIdx ?? 0,
    fnControlIdx: opts.footnote?.controlIdx ?? 0,
    fnFootnoteIndex: opts.footnote?.footnoteIndex ?? 0,
    fnPageNum: opts.footnote?.pageNum ?? 0,
    fnInnerParaIdx: opts.footnote?.innerParaIdx ?? 0,
    fnCharOffset: opts.footnote?.charOffset ?? 0,
    setFnCursorPosition: (innerParaIdx: number, offset: number) => {
      cursor.fnInnerParaIdx = innerParaIdx
      cursor.fnCharOffset = offset
    },
  }

  const ih: any = {
    active: true,
    insertMode: true,
    isComposing: false,
    compositionAnchor: null,
    compositionLength: 0,
    compositionBodyLogical: false,
    headerFooterSelectionComposition: false,
    _compositionCovered: '',
    _compositionFragment: null,
    _lastCompositionText: '',
    _lastComposedText: '',
    textarea,
    cursor,
    wasm,
    history,
    canDeleteSelectionInFormMode: opts.canDeleteSelection,
    canInsertTextInFormMode: opts.canInsert,
    deleteSelection: vi.fn((options?: { deferRecord?: boolean }) => {
      const sel = cursor.getSelectionOrdered()
      if (!sel) return
      const deleted = [...docState.body].slice(sel.start.charOffset, sel.end.charOffset).join('')
      const cmd: EditCommandLike = {
        type: 'deleteSelection',
        execute: () => {
          const chars = [...docState.body]
          chars.splice(sel.start.charOffset, sel.end.charOffset - sel.start.charOffset)
          docState.body = chars.join('')
          return { ...sel.start }
        },
        undo: () => {
          const chars = [...docState.body]
          chars.splice(sel.start.charOffset, 0, ...deleted)
          docState.body = chars.join('')
          return { ...sel.end }
        },
      }
      cursor.clearSelection()
      if (options?.deferRecord) {
        const pos = cmd.execute(wasm)
        cursor.moveTo(pos)
      } else {
        const pos = history.execute(cmd, wasm)
        cursor.moveTo(pos)
      }
    }),
    afterEdit: vi.fn(),
    resetRawTextMutationEffects: vi.fn(),
    consumeRawTextMutationBeforeCursor: () => false,
    replaceTextAtRaw: (anchor: { charOffset: number }, count: number, text: string) => {
      opts.replaceHook?.(anchor, count, text, ih)
      // Mirror upstream input-handler-text.ts:901-907: HF/FN delete first, then insert (non-atomic).
      if (cursor.isInHeaderFooter()) {
        if (count > 0) {
          wasm.deleteTextInHeaderFooter(
            cursor.hfSectionIdx,
            cursor.headerFooterMode === 'header',
            cursor.hfApplyTo,
            cursor.hfParaIdx,
            anchor.charOffset,
            count,
          )
        }
        if (text.length > 0) {
          wasm.insertTextInHeaderFooter(
            cursor.hfSectionIdx,
            cursor.headerFooterMode === 'header',
            cursor.hfApplyTo,
            cursor.hfParaIdx,
            anchor.charOffset,
            text,
          )
        }
        return
      }
      if (cursor.isInFootnote()) {
        if (count > 0) {
          wasm.deleteTextInFootnote(
            cursor.fnSectionIdx,
            cursor.fnParaIdx,
            cursor.fnControlIdx,
            cursor.fnInnerParaIdx,
            anchor.charOffset,
            count,
          )
        }
        if (text.length > 0) {
          wasm.insertTextInFootnote(
            cursor.fnSectionIdx,
            cursor.fnParaIdx,
            cursor.fnControlIdx,
            cursor.fnInnerParaIdx,
            anchor.charOffset,
            text,
          )
        }
        return
      }
      const offset =
        opts.logical && ih.isComposing && ih.compositionBodyLogical
          ? opts.logical.textOffset
          : anchor.charOffset
      if (opts.logical?.fragmentId !== undefined && ih.isComposing && ih.compositionBodyLogical) {
        ih._compositionFragment = opts.logical.fragmentId
      }
      const chars = [...docState.body]
      chars.splice(offset, count, ...text)
      docState.body = chars.join('')
    },
    getTextAt: (anchor: { charOffset: number }, count: number) =>
      [...docState.body].slice(anchor.charOffset, anchor.charOffset + count).join(''),
    afterTextInputEdit: (_anchor: unknown, _after: unknown, optsArg: { insertedText: string }) => {
      edits.push(optsArg.insertedText)
    },
    executeOperation: vi.fn((op: { kind: string; command: EditCommandLike }) => {
      if (op.kind === 'record') {
        recorded.push(op.command)
        history.recordWithoutExecute(op.command, wasm)
      }
    }),
  }

  const charCount = (s: string) => [...s].length
  const createCommand = (
    mode: 'body' | 'headerFooter' | 'footnote',
    anchor: any,
    text: string,
    _ih: unknown,
    meta?: WebKitModelessCommitMeta,
  ): EditCommandLike => ({
    type: `insert:${mode}`,
    mode,
    anchor,
    text,
    meta,
    execute: () => {
      const targetKey =
        mode === 'headerFooter' ? 'headerFooter' : mode === 'footnote' ? 'footnote' : 'body'
      const offset = meta?.bodyLogical && opts.logical ? opts.logical.textOffset : anchor.charOffset
      const chars = [...docState[targetKey]]
      chars.splice(offset, 0, ...text)
      docState[targetKey] = chars.join('')
      return { ...anchor, charOffset: anchor.charOffset + charCount(text) }
    },
    undo: () => {
      const targetKey =
        mode === 'headerFooter' ? 'headerFooter' : mode === 'footnote' ? 'footnote' : 'body'
      const offset = meta?.bodyLogical && opts.logical ? opts.logical.textOffset : anchor.charOffset
      const chars = [...docState[targetKey]]
      chars.splice(offset, charCount(text))
      docState[targetKey] = chars.join('')
      return { ...anchor }
    },
  })

  return {
    ih,
    cursor,
    wasm,
    history,
    snapshots,
    textarea,
    doc,
    win,
    recorded,
    edits,
    setInHeaderFooter: (value: boolean) => {
      inHeaderFooter = value
    },
    setInFootnote: (value: boolean) => {
      inFootnote = value
    },
    getDocText: () => docState.body,
    getHeaderFooterText: () => docState.headerFooter,
    getFootnoteText: () => docState.footnote,
    getCaret: () => caret,
    getSelection: () => selection,
    /** Mirrors pinned rhwp input-handler.ts:3038-3057 & 3206-3232 (`handleUndo` + `restoreSelectionAfterUndo`). */
    handleUndo() {
      const newPos = history.undo(wasm)
      if (!newPos) return null
      cursor.clearSelection()
      cursor.moveTo(newPos)
      const cmd = history.peekRedoTop() as
        (EditCommandLike & { selectionBefore?: () => any }) | null
      const range = cmd?.selectionBefore?.()
      if (range && !('mode' in range)) {
        if (range.start.sectionIndex === range.end.sectionIndex) {
          cursor.selectRange(range.start, range.end, range.blockPhase)
        }
      }
      return newPos
    },
    input(value: string, inputType?: string) {
      textarea.value = value
      return handleWebKitModelessInput(
        ih,
        { inputType } as InputEvent,
        value,
        charCount,
        createCommand,
      )
    },
  }
}

describe('webkit-modeless-ime', () => {
  it('restricts platform detection strictly to desktop macOS WebKit', () => {
    expect(isMacWebKit(MAC_WKWEBVIEW_NAV)).toBe(true)
    expect(
      isMacWebKit({
        userAgent:
          'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15',
        platform: 'MacIntel',
        maxTouchPoints: 0,
      }),
    ).toBe(true)
    expect(isMacWebKit(WIN_WEBVIEW2_NAV)).toBe(false)
    expect(isMacWebKit(MAC_CHROME_NAV)).toBe(false)
    expect(
      isMacWebKit({
        userAgent:
          'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Electron/33.0.0 Chrome/130.0.0.0 Safari/537.36',
        platform: 'MacIntel',
        maxTouchPoints: 0,
      }),
    ).toBe(false)
    expect(
      isMacWebKit({
        userAgent:
          'Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:131.0) Gecko/20100101 Firefox/131.0',
        platform: 'MacIntel',
        maxTouchPoints: 0,
      }),
    ).toBe(false)
    expect(
      isMacWebKit({
        userAgent:
          'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)',
        platform: 'MacIntel',
        maxTouchPoints: 5,
      }),
    ).toBe(false)
  })

  it('ignores non-composing jamo input on Chromium and Windows WebView2', () => {
    const winEnv = makeHandler('', { navigator: WIN_WEBVIEW2_NAV })
    expect(winEnv.input('ㅎ', 'insertText')).toBe(false)
    expect(winEnv.ih._webkitModelessIme).toBeUndefined()

    const chromeEnv = makeHandler('', { navigator: MAC_CHROME_NAV })
    expect(chromeEnv.input('ㅎ', 'insertText')).toBe(false)
    expect(chromeEnv.ih._webkitModelessIme).toBeUndefined()
  })

  it('detects single Hangul jamo insertText as a modeless start and ignores ASCII or paste', () => {
    expect(isModelessHangulStart('ㅎ', 'insertText')).toBe(true)
    expect(isModelessHangulStart('ㅏ', 'insertText')).toBe(true)
    expect(isModelessHangulStart('a', 'insertText')).toBe(false)
    expect(isModelessHangulStart('한', 'insertText')).toBe(false)
    expect(isModelessHangulStart('ㅎ', 'insertFromPaste')).toBe(false)
    expect(isModelessHangulStart('ㅎ', undefined)).toBe(false)
  })

  it('keeps textarea intact across macOS modeless Korean replacement updates so gksrmf composes 한글', () => {
    const env = makeHandler()
    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(env.textarea.value).toBe('ㅎ')
    expect(env.getDocText()).toBe('ㅎ')

    env.textarea.dispatch('keydown', { key: 'ㅎ', keyCode: 229, isComposing: false })
    expect(env.textarea.value).toBe('ㅎ')
    expect(env.recorded).toHaveLength(0)

    expect(env.input('하', 'insertReplacementText')).toBe(true)
    expect(env.getDocText()).toBe('하')
    expect(env.textarea.value).toBe('하')

    expect(env.input('한', 'insertReplacementText')).toBe(true)
    expect(env.getDocText()).toBe('한')

    expect(env.input('한ㄱ', 'insertText')).toBe(true)
    expect(env.getDocText()).toBe('한ㄱ')

    expect(env.input('한그', 'insertReplacementText')).toBe(true)
    expect(env.getDocText()).toBe('한그')

    expect(env.input('한글', 'insertReplacementText')).toBe(true)
    expect(env.getDocText()).toBe('한글')
    expect(env.getCaret()).toBe(2)

    env.textarea.dispatch('keydown', { key: 'Enter', keyCode: 13, isComposing: false })
    expect(env.textarea.value).toBe('')
    expect(env.history.undoStack).toHaveLength(1)
    expect(env.recorded[0]).toMatchObject({
      mode: 'body',
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 0 },
      text: '한글',
    })
    // One undo removes the composed text cleanly.
    env.history.undo(env.wasm)
    expect(env.getDocText()).toBe('')
  })

  it('replaces a selection as one snapshot undo entry so a single undo restores the original text', () => {
    const env = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4, blockPhase: 1 },
    })

    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(env.ih.deleteSelection).toHaveBeenCalledWith({ deferRecord: true })
    expect(env.getDocText()).toBe('hㅎo')
    // No history mutation until commit.
    expect(env.history.undoStack).toHaveLength(0)

    expect(env.input('하', 'insertReplacementText')).toBe(true)
    expect(env.input('한', 'insertReplacementText')).toBe(true)
    expect(env.input('한ㄱ', 'insertText')).toBe(true)
    expect(env.input('한그', 'insertReplacementText')).toBe(true)
    expect(env.input('한글', 'insertReplacementText')).toBe(true)
    expect(env.getDocText()).toBe('h한글o')

    env.textarea.dispatch('blur')
    // Exactly ONE undo entry covers both deleting 'ell' and inserting '한글'.
    expect(env.history.undoStack).toHaveLength(1)
    expect(env.snapshots.size).toBe(1)

    // Verify pinned rhwp BodySelectionSnapshot contract ({ start, end, blockPhase }).
    const recordedCmd = env.history.undoStack[0] as EditCommandLike & {
      selectionBefore?: () => any
    }
    expect(recordedCmd.selectionBefore?.()).toEqual({
      start: { sectionIndex: 0, paragraphIndex: 0, charOffset: 1 },
      end: { sectionIndex: 0, paragraphIndex: 0, charOffset: 4 },
      blockPhase: 1,
    })

    // Exercise pinned rhwp handleUndo -> restoreSelectionAfterUndo (reads range.start / range.end).
    const undonePos = env.handleUndo()
    expect(env.getDocText()).toBe('hello')
    expect(undonePos).toEqual({ sectionIndex: 0, paragraphIndex: 0, charOffset: 0 })
    expect(env.getSelection()).toEqual({
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 1 },
      focus: { sectionIndex: 0, paragraphIndex: 0, charOffset: 4 },
      blockPhase: 1,
    })
    expect(env.snapshots.size).toBe(2)

    const redonePos = env.history.redo(env.wasm)
    expect(env.getDocText()).toBe('h한글o')
    expect(redonePos).toEqual({ sectionIndex: 0, paragraphIndex: 0, charOffset: 3 })
    expect(env.snapshots.size).toBe(1)

    // Handing off a selection replacement into compositionstart -> compositionend also satisfies handleUndo.
    const handoffEnv = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4, blockPhase: 2 },
    })
    expect(handoffEnv.input('ㅎ', 'insertText')).toBe(true)
    expect(adoptWebKitModelessComposition(handoffEnv.ih)).toBe(true)
    handoffEnv.ih.replaceTextAtRaw(handoffEnv.ih.compositionAnchor, 1, '한')
    expect(
      finishWebKitModelessComposition(handoffEnv.ih, handoffEnv.ih.compositionAnchor, 1, null),
    ).toBe(true)
    expect(handoffEnv.history.undoStack).toHaveLength(1)
    handoffEnv.handleUndo()
    expect(handoffEnv.getDocText()).toBe('hello')
    expect(handoffEnv.getSelection()).toEqual({
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 1 },
      focus: { sectionIndex: 0, paragraphIndex: 0, charOffset: 4 },
      blockPhase: 2,
    })
  })

  it('consumes input in onInput without touching selection or undo/redo when initial saveSnapshot throws', () => {
    const env = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4, blockPhase: 2 },
      saveSnapshotHook: (call) => {
        if (call === 1) throw new Error('snapshot store full')
      },
      seedRedo: true,
    })
    const checkpoint = env.history.recoveryCheckpoint()
    const fallbackInsert = vi.fn()

    // Simulate patched input-handler-text.ts onInput: returning false falls through to
    // deleteSelection() + InsertTextCommand (two separate undo entries, wiping redo).
    const onInput = (value: string, inputType: string) => {
      if (env.input(value, inputType)) return
      env.textarea.value = ''
      if (env.cursor.hasSelection()) env.ih.deleteSelection()
      fallbackInsert(value)
    }

    onInput('ㅎ', 'insertText')

    expect(env.ih.deleteSelection).not.toHaveBeenCalled()
    expect(fallbackInsert).not.toHaveBeenCalled()
    expect(env.getDocText()).toBe('hello')
    expect(env.getSelection()).toEqual({
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 1 },
      focus: { sectionIndex: 0, paragraphIndex: 0, charOffset: 4 },
      blockPhase: 2,
    })
    expect(env.textarea.value).toBe('')
    expect(env.ih._webkitModelessIme).toBeUndefined()
    expect(env.snapshots.size).toBe(0)
    expect(checkpoint()).toBe(true)
  })

  it('restores selection and preserves undo/redo stacks when step snapshot acquisition throws after deleteSelection', () => {
    // 1st saveSnapshot succeeds (beforeSnapshotId before deleteSelection); 2nd throws (stepSnapshotId).
    const stepFail = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4, blockPhase: 2 },
      saveSnapshotHook: (call) => {
        if (call === 2) throw new Error('snapshot store full')
      },
      seedRedo: true,
    })
    const checkStepFail = stepFail.history.recoveryCheckpoint()
    expect(stepFail.input('ㅎ', 'insertText')).toBe(true)
    expect(stepFail.getDocText()).toBe('hello')
    expect(stepFail.getSelection()).toEqual({
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 1 },
      focus: { sectionIndex: 0, paragraphIndex: 0, charOffset: 4 },
      blockPhase: 2,
    })
    expect(stepFail.ih._webkitModelessIme).toBeNull()
    expect(stepFail.textarea.value).toBe('')
    expect(stepFail.snapshots.size).toBe(0)
    expect(checkStepFail()).toBe(true)

    // On a subsequent composition update (state.length > 0), step snapshot failure preserves prior text & history.
    const secondStepFail = makeHandler('', {
      saveSnapshotHook: (call) => {
        if (call === 2) throw new Error('snapshot store full')
      },
      seedRedo: true,
    })
    const checkSecond = secondStepFail.history.recoveryCheckpoint()
    expect(secondStepFail.input('ㅎ', 'insertText')).toBe(true)
    expect(secondStepFail.getDocText()).toBe('ㅎ')
    expect(secondStepFail.input('하', 'insertReplacementText')).toBe(true)
    expect(secondStepFail.getDocText()).toBe('ㅎ')
    expect(secondStepFail.textarea.value).toBe('ㅎ')
    expect(secondStepFail.snapshots.size).toBe(0)
    expect(checkSecond()).toBe(true)
  })

  it('leaves existing undo and redo stacks completely unchanged on selection refusal or first-insert failure', () => {
    // Case 1: insertion refused at selection start before deleting selection.
    const refused = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4 },
      canInsert: () => false,
      seedRedo: true,
    })
    const checkRefused = refused.history.recoveryCheckpoint()
    expect(refused.input('ㅎ', 'insertText')).toBe(true)
    expect(refused.ih.deleteSelection).not.toHaveBeenCalled()
    expect(refused.getDocText()).toBe('hello')
    expect(refused.snapshots.size).toBe(0)
    expect(checkRefused()).toBe(true)

    // Case 2: first replace throws right after deferred selection delete -> snapshot restored, redo preserved.
    const failed = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4, blockPhase: 2 },
      replaceHook: () => {
        throw new Error('insert refused')
      },
      seedRedo: true,
    })
    const checkFailed = failed.history.recoveryCheckpoint()
    expect(failed.input('ㅎ', 'insertText')).toBe(true)
    expect(failed.getDocText()).toBe('hello')
    expect(failed.getSelection()).toEqual({
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 1 },
      focus: { sectionIndex: 0, paragraphIndex: 0, charOffset: 4 },
      blockPhase: 2,
    })
    expect(failed.ih._webkitModelessIme).toBeNull()
    expect(failed.snapshots.size).toBe(0)
    expect(checkFailed()).toBe(true)

    // Case 3: post-delete form-mode refusal -> snapshot restored, redo preserved.
    let insertChecks = 0
    const postRefused = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4 },
      canInsert: () => ++insertChecks === 1,
      seedRedo: true,
    })
    const checkPostRefused = postRefused.history.recoveryCheckpoint()
    expect(postRefused.input('ㅎ', 'insertText')).toBe(true)
    expect(postRefused.getDocText()).toBe('hello')
    expect(postRefused.snapshots.size).toBe(0)
    expect(checkPostRefused()).toBe(true)
  })

  it('preserves body text, previous composition, and existing undo/redo stacks when a second replace throws', () => {
    let calls = 0
    const env = makeHandler('', {
      seedRedo: true,
      replaceHook: () => {
        calls++
        if (calls === 2) throw new Error('deferred replace rejected')
      },
    })
    const checkpoint = env.history.recoveryCheckpoint()

    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(env.getDocText()).toBe('ㅎ')
    expect(checkpoint()).toBe(true)

    // Second replace throws: body stays 'ㅎ', textarea keeps 'ㅎ', undo/redo untouched by the failure.
    expect(env.input('하', 'insertReplacementText')).toBe(true)
    expect(env.getDocText()).toBe('ㅎ')
    expect(env.getCaret()).toBe(1)
    expect(env.textarea.value).toBe('ㅎ')
    expect(env.snapshots.size).toBe(0)
    expect(checkpoint()).toBe(true)

    // Subsequent commit records 'ㅎ' onto undo history so one undo removes it cleanly.
    env.textarea.dispatch('blur')
    expect(env.recorded).toHaveLength(1)
    expect(env.recorded[0]).toMatchObject({ mode: 'body', text: 'ㅎ' })
    env.history.undo(env.wasm)
    expect(env.getDocText()).toBe('')
  })

  it('restores prior header/footer and footnote composition when delete succeeds but second insert throws', () => {
    // Header/Footer: deleteTextInHeaderFooter deletes 'ㅎ', then insertTextInHeaderFooter('하') throws.
    let hfInserts = 0
    const hfEnv = makeHandler('', {
      seedRedo: true,
      headerFooter: {
        sectionIdx: 2,
        mode: 'header',
        applyTo: 'even',
        previewPage: 1,
        paraIdx: 3,
        charOffset: 0,
      },
      insertHeaderFooterHook: () => {
        hfInserts++
        if (hfInserts === 2) throw new Error('header insert failed after delete')
      },
    })
    const hfCheckpoint = hfEnv.history.recoveryCheckpoint()

    expect(hfEnv.input('ㅎ', 'insertText')).toBe(true)
    expect(hfEnv.getHeaderFooterText()).toBe('ㅎ')

    // Second replace deletes 'ㅎ' then throws on insert -> snapshot restores 'ㅎ', history untouched.
    expect(hfEnv.input('하', 'insertReplacementText')).toBe(true)
    expect(hfEnv.getHeaderFooterText()).toBe('ㅎ')
    expect(hfEnv.textarea.value).toBe('ㅎ')
    expect(hfEnv.snapshots.size).toBe(0)
    expect(hfCheckpoint()).toBe(true)

    // Committing after exiting header/footer still records the start-time target and undoes cleanly.
    hfEnv.setInHeaderFooter(false)
    hfEnv.cursor.hfSectionIdx = 0
    hfEnv.cursor.hfParaIdx = 0
    hfEnv.textarea.dispatch('blur')
    expect(hfEnv.recorded).toHaveLength(1)
    expect(hfEnv.recorded[0]).toMatchObject({
      mode: 'headerFooter',
      text: 'ㅎ',
      meta: {
        hfTarget: {
          target: { sectionIdx: 2, isHeader: true, applyTo: 'even', previewPage: 1 },
          paraIdx: 3,
        },
      },
    })
    hfEnv.history.undo(hfEnv.wasm)
    expect(hfEnv.getHeaderFooterText()).toBe('')

    // Footnote: deleteTextInFootnote deletes 'ㅎ', then insertTextInFootnote('하') throws.
    let fnInserts = 0
    const fnEnv = makeHandler('', {
      seedRedo: true,
      footnote: {
        sectionIdx: 1,
        paraIdx: 4,
        controlIdx: 2,
        footnoteIndex: 5,
        pageNum: 3,
        innerParaIdx: 1,
        charOffset: 0,
      },
      insertFootnoteHook: () => {
        fnInserts++
        if (fnInserts === 2) throw new Error('footnote insert failed after delete')
      },
    })
    const fnCheckpoint = fnEnv.history.recoveryCheckpoint()

    expect(fnEnv.input('ㅎ', 'insertText')).toBe(true)
    expect(fnEnv.getFootnoteText()).toBe('ㅎ')

    expect(fnEnv.input('하', 'insertReplacementText')).toBe(true)
    expect(fnEnv.getFootnoteText()).toBe('ㅎ')
    expect(fnEnv.textarea.value).toBe('ㅎ')
    expect(fnEnv.snapshots.size).toBe(0)
    expect(fnCheckpoint()).toBe(true)

    fnEnv.setInFootnote(false)
    fnEnv.cursor.fnSectionIdx = 0
    fnEnv.cursor.fnInnerParaIdx = 0
    fnEnv.textarea.dispatch('blur')
    expect(fnEnv.recorded).toHaveLength(1)
    expect(fnEnv.recorded[0]).toMatchObject({
      mode: 'footnote',
      text: 'ㅎ',
      meta: {
        fnTarget: {
          target: { sectionIdx: 1, paraIdx: 4, controlIdx: 2, footnoteIndex: 5, pageNum: 3 },
          innerParaIdx: 1,
        },
      },
    })
    fnEnv.history.undo(fnEnv.wasm)
    expect(fnEnv.getFootnoteText()).toBe('')
  })

  it('preserves bodyLogical state across logical-offset updates, compositionstart handoff, and commit', () => {
    const seenLogicalFlags: Array<{ composing: boolean; bodyLogical: boolean }> = []
    const env = makeHandler('abcd', {
      logical: {
        charOffset: 5,
        paragraphLength: 4,
        logicalLength: 5,
        textOffset: 4,
        fragmentId: 77,
      },
      replaceHook: (_anchor, _count, _text, ih) => {
        seenLogicalFlags.push({
          composing: ih.isComposing,
          bodyLogical: ih.compositionBodyLogical,
        })
      },
    })

    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(seenLogicalFlags).toEqual([{ composing: true, bodyLogical: true }])
    expect(env.ih.isComposing).toBe(false)
    expect(env.ih.compositionBodyLogical).toBe(false)
    expect(env.getDocText()).toBe('abcdㅎ')

    env.textarea.dispatch('blur')
    expect(env.recorded).toHaveLength(1)
    expect(env.recorded[0]).toMatchObject({
      mode: 'body',
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 5 },
      text: 'ㅎ',
      meta: { bodyLogical: true, fragmentId: 77 },
    })

    const handoffEnv = makeHandler('abcd', {
      logical: {
        charOffset: 5,
        paragraphLength: 4,
        logicalLength: 5,
        textOffset: 4,
        fragmentId: 88,
      },
    })
    expect(handoffEnv.input('ㅎ', 'insertText')).toBe(true)
    expect(adoptWebKitModelessComposition(handoffEnv.ih)).toBe(true)
    expect(handoffEnv.ih.isComposing).toBe(true)
    expect(handoffEnv.ih.compositionBodyLogical).toBe(true)
    expect(handoffEnv.ih._compositionFragment).toBe(88)
  })

  it('commits immediately when a trailing non-Hangul character arrives (e.g. space)', () => {
    const env = makeHandler()
    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(env.input('한', 'insertReplacementText')).toBe(true)
    expect(env.input('한 ', 'insertText')).toBe(true)
    expect(env.getDocText()).toBe('한 ')
    expect(env.textarea.value).toBe('')
    expect(env.recorded).toHaveLength(1)
    expect(env.recorded[0]?.text).toBe('한 ')
  })

  it('leaves normal ASCII typing and post-compositionend ghost input untouched', () => {
    const env = makeHandler()
    expect(env.input('S', 'insertText')).toBe(false)

    env.ih._lastComposedText = 'ㅎ'
    expect(env.input('ㅎ', 'insertText')).toBe(false)
    expect(env.ih._webkitModelessIme).toBeUndefined()
  })

  it('commits on blur and removes temporary boundary listeners', () => {
    const env = makeHandler()
    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(env.input('한', 'insertReplacementText')).toBe(true)
    env.textarea.dispatch('blur')
    expect(env.textarea.value).toBe('')
    expect(env.recorded).toHaveLength(1)
    expect(env.textarea.listeners.keydown?.size ?? 0).toBe(0)
    expect(env.doc.listeners.mousedown?.size ?? 0).toBe(0)
    commitWebKitModelessIme(env.ih)
    expect(env.recorded).toHaveLength(1)
  })
})
