import { describe, expect, it, vi } from 'vitest'
import {
  adoptWebKitModelessComposition,
  commitWebKitModelessIme,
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
    selection?: { startOffset: number; endOffset: number } | null
    canInsert?: (pos: any) => boolean
    canDeleteSelection?: () => boolean
    replaceHook?: (anchor: any, count: number, text: string, ih: any) => void
    headerFooter?: {
      sectionIdx: number
      mode: 'header' | 'footer'
      applyTo: string
      previewPage: number
      paraIdx: number
      charOffset: number
    }
    footnote?: {
      sectionIdx: number
      paraIdx: number
      controlIdx: number
      footnoteIndex: number
      pageNum: number
      innerParaIdx: number
      charOffset: number
    }
    logical?: {
      charOffset: number
      paragraphLength: number
      logicalLength: number
      textOffset: number
      fragmentId?: number
    }
  } = {},
) {
  let docText = initialText
  let caret = opts.logical?.charOffset ?? 0
  let selection = opts.selection ?? null
  let savedBeforeDelete: { docText: string; caret: number; selection: typeof selection } | null =
    null
  const win = { ...makeTarget(), navigator: opts.navigator ?? MAC_WKWEBVIEW_NAV }
  const doc = { ...makeTarget(), defaultView: win }
  const textarea = { ...makeTarget(), value: '', ownerDocument: doc }
  const recorded: Array<{
    mode: string
    anchor: any
    text: string
    meta?: WebKitModelessCommitMeta
  }> = []
  const edits: string[] = []
  let inHeaderFooter = Boolean(opts.headerFooter)
  let inFootnote = Boolean(opts.footnote)

  const cursor: any = {
    isInHeaderFooter: () => inHeaderFooter,
    isInFootnote: () => inFootnote,
    hasSelection: () => selection !== null,
    getSelectionOrdered: () =>
      selection
        ? {
            start: { sectionIndex: 0, paragraphIndex: 0, charOffset: selection.startOffset },
            end: { sectionIndex: 0, paragraphIndex: 0, charOffset: selection.endOffset },
          }
        : null,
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
    wasm: opts.logical
      ? {
          getParagraphLength: () => opts.logical!.paragraphLength,
          getLogicalLength: () => opts.logical!.logicalLength,
          logicalToTextOffset: () => opts.logical!.textOffset,
          discardDeleteFragment: vi.fn(),
        }
      : { discardDeleteFragment: vi.fn() },
    canDeleteSelectionInFormMode: opts.canDeleteSelection,
    canInsertTextInFormMode: opts.canInsert,
    deleteSelection: vi.fn(() => {
      if (!selection) return
      savedBeforeDelete = { docText, caret, selection }
      const chars = [...docText]
      chars.splice(selection.startOffset, selection.endOffset - selection.startOffset)
      docText = chars.join('')
      caret = selection.startOffset
      selection = null
    }),
    handleUndo: vi.fn(() => {
      if (!savedBeforeDelete) return
      docText = savedBeforeDelete.docText
      caret = savedBeforeDelete.caret
      selection = savedBeforeDelete.selection
      savedBeforeDelete = null
    }),
    afterEdit: vi.fn(),
    resetRawTextMutationEffects: vi.fn(),
    consumeRawTextMutationBeforeCursor: () => false,
    replaceTextAtRaw: (anchor: { charOffset: number }, count: number, text: string) => {
      opts.replaceHook?.(anchor, count, text, ih)
      const offset =
        opts.logical && ih.isComposing && ih.compositionBodyLogical
          ? opts.logical.textOffset
          : anchor.charOffset
      if (opts.logical?.fragmentId !== undefined && ih.isComposing && ih.compositionBodyLogical) {
        ih._compositionFragment = opts.logical.fragmentId
      }
      const chars = [...docText]
      chars.splice(offset, count, ...text)
      docText = chars.join('')
    },
    getTextAt: (anchor: { charOffset: number }, count: number) =>
      [...docText].slice(anchor.charOffset, anchor.charOffset + count).join(''),
    afterTextInputEdit: (_anchor: unknown, _after: unknown, optsArg: { insertedText: string }) => {
      edits.push(optsArg.insertedText)
    },
    executeOperation: vi.fn((op: { kind: string; command: any }) => {
      if (op.kind === 'record') recorded.push(op.command)
    }),
  }

  const charCount = (s: string) => [...s].length
  const createCommand = (
    mode: string,
    anchor: unknown,
    text: string,
    _ih: unknown,
    meta?: WebKitModelessCommitMeta,
  ) => ({ mode, anchor, text, meta })

  return {
    ih,
    cursor,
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
    getDocText: () => docText,
    getCaret: () => caret,
    getSelection: () => selection,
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
    // Exact macOS WKWebView Korean 2-Set modeless flow: insertText('ㅎ') + keydown(229) + replacements.
    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(env.textarea.value).toBe('ㅎ')
    expect(env.getDocText()).toBe('ㅎ')

    // IME keydown with keyCode 229 must not prematurely clear textarea or commit.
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

    // Non-IME keydown (e.g. Enter or Cmd+Z) commits once into undo history and clears textarea.
    env.textarea.dispatch('keydown', { key: 'Enter', keyCode: 13, isComposing: false })
    expect(env.textarea.value).toBe('')
    expect(env.recorded).toHaveLength(1)
    expect(env.recorded[0]).toMatchObject({
      mode: 'body',
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 0 },
      text: '한글',
    })
  })

  it('preserves document text, previous composition, and undo history when a second replace throws', () => {
    let calls = 0
    const env = makeHandler('', {
      replaceHook: () => {
        calls++
        if (calls === 2) throw new Error('deferred replace rejected')
      },
    })

    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(env.getDocText()).toBe('ㅎ')
    expect(env.recorded).toHaveLength(0)

    // Second replace throws: document stays 'ㅎ', undo stack records 'ㅎ' (not 0), state clears cleanly.
    expect(env.input('하', 'insertReplacementText')).toBe(true)
    expect(env.getDocText()).toBe('ㅎ')
    expect(env.getCaret()).toBe(1)
    expect(env.textarea.value).toBe('')
    expect(env.ih._webkitModelessIme).toBeNull()
    expect(env.recorded).toHaveLength(1)
    expect(env.recorded[0]).toMatchObject({
      mode: 'body',
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 0 },
      text: 'ㅎ',
    })
  })

  it('keeps selection replacement atomic when form mode refuses insertion or first replace throws', () => {
    // Case 1: insertion at selection start is refused before deleting selection.
    const refused = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4 },
      canInsert: () => false,
    })
    expect(refused.input('ㅎ', 'insertText')).toBe(true)
    expect(refused.ih.deleteSelection).not.toHaveBeenCalled()
    expect(refused.getDocText()).toBe('hello')
    expect(refused.getSelection()).toEqual({ startOffset: 1, endOffset: 4 })
    expect(refused.recorded).toHaveLength(0)

    // Case 2: first replace throws right after deleting selection -> rollback restores selection atomically.
    const failed = makeHandler('hello', {
      selection: { startOffset: 1, endOffset: 4 },
      replaceHook: () => {
        throw new Error('insert refused')
      },
    })
    expect(failed.input('ㅎ', 'insertText')).toBe(true)
    expect(failed.ih.deleteSelection).toHaveBeenCalledOnce()
    expect(failed.ih.handleUndo).toHaveBeenCalledOnce()
    expect(failed.getDocText()).toBe('hello')
    expect(failed.getSelection()).toEqual({ startOffset: 1, endOffset: 4 })
    expect(failed.ih._webkitModelessIme).toBeNull()
    expect(failed.recorded).toHaveLength(0)
  })

  it('snapshots header/footer and footnote coordinates at start so late commit stays accurate', () => {
    const hfEnv = makeHandler('', {
      headerFooter: {
        sectionIdx: 2,
        mode: 'header',
        applyTo: 'even',
        previewPage: 1,
        paraIdx: 3,
        charOffset: 0,
      },
    })
    expect(hfEnv.input('ㅎ', 'insertText')).toBe(true)
    expect(hfEnv.input('한', 'insertReplacementText')).toBe(true)
    // Simulate exiting/changing header-footer coordinates before blur fires commit.
    hfEnv.setInHeaderFooter(false)
    hfEnv.cursor.hfSectionIdx = 0
    hfEnv.cursor.hfParaIdx = 0
    hfEnv.cursor.headerFooterMode = 'footer'
    hfEnv.textarea.dispatch('blur')

    expect(hfEnv.recorded).toHaveLength(1)
    expect(hfEnv.recorded[0]).toMatchObject({
      mode: 'headerFooter',
      text: '한',
      meta: {
        hfTarget: {
          target: { sectionIdx: 2, isHeader: true, applyTo: 'even', previewPage: 1 },
          paraIdx: 3,
        },
      },
    })

    const fnEnv = makeHandler('', {
      footnote: {
        sectionIdx: 1,
        paraIdx: 4,
        controlIdx: 2,
        footnoteIndex: 5,
        pageNum: 3,
        innerParaIdx: 1,
        charOffset: 0,
      },
    })
    expect(fnEnv.input('ㅎ', 'insertText')).toBe(true)
    expect(fnEnv.input('한', 'insertReplacementText')).toBe(true)
    fnEnv.setInFootnote(false)
    fnEnv.cursor.fnSectionIdx = 0
    fnEnv.cursor.fnInnerParaIdx = 0
    fnEnv.textarea.dispatch('blur')

    expect(fnEnv.recorded).toHaveLength(1)
    expect(fnEnv.recorded[0]).toMatchObject({
      mode: 'footnote',
      text: '한',
      meta: {
        fnTarget: {
          target: { sectionIdx: 1, paraIdx: 4, controlIdx: 2, footnoteIndex: 5, pageNum: 3 },
          innerParaIdx: 1,
        },
      },
    })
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

    // Commit converts logical offset via logicalToTextOffset and carries bodyLogical + fragmentId.
    env.textarea.dispatch('blur')
    expect(env.recorded).toHaveLength(1)
    expect(env.recorded[0]).toMatchObject({
      mode: 'body',
      anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 5 },
      text: 'ㅎ',
      meta: { bodyLogical: true, fragmentId: 77 },
    })

    // Transition into compositionstart also preserves compositionBodyLogical and fragmentId.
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

  it('hands off an active modeless span when macOS transitions into explicit compositionstart', () => {
    const env = makeHandler()
    expect(env.input('ㅎ', 'insertText')).toBe(true)
    expect(env.getDocText()).toBe('ㅎ')

    expect(adoptWebKitModelessComposition(env.ih)).toBe(true)
    expect(env.ih.isComposing).toBe(true)
    expect(env.ih.compositionAnchor).toEqual({ sectionIndex: 0, paragraphIndex: 0, charOffset: 0 })
    expect(env.ih.compositionLength).toBe(1)
    expect(env.ih._webkitModelessIme).toBeNull()
    expect(env.textarea.listeners.blur?.size ?? 0).toBe(0)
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
    // Calling commit again is a safe no-op.
    commitWebKitModelessIme(env.ih)
    expect(env.recorded).toHaveLength(1)
  })
})
