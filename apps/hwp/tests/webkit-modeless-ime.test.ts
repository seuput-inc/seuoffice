import { describe, expect, it, vi } from 'vitest'
import {
  adoptWebKitModelessComposition,
  commitWebKitModelessIme,
  handleWebKitModelessInput,
  isModelessHangulStart,
} from '../studio-plugin/webkit-modeless-ime.mjs'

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

function makeHandler(initialText = '') {
  let docText = initialText
  let caret = 0
  const win = makeTarget()
  const doc = { ...makeTarget(), defaultView: win }
  const textarea = { ...makeTarget(), value: '', ownerDocument: doc }
  const recorded: Array<{ mode: string; anchor: any; text: string }> = []
  const edits: string[] = []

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
    cursor: {
      isInHeaderFooter: () => false,
      isInFootnote: () => false,
      hasSelection: () => false,
      getPosition: () => ({ sectionIndex: 0, paragraphIndex: 0, charOffset: caret }),
      getRect: () => ({ pageIndex: 0 }),
      moveTo: (pos: { charOffset: number }) => {
        caret = pos.charOffset
      },
    },
    resetRawTextMutationEffects: vi.fn(),
    consumeRawTextMutationBeforeCursor: () => false,
    replaceTextAtRaw: (anchor: { charOffset: number }, count: number, text: string) => {
      const chars = [...docText]
      chars.splice(anchor.charOffset, count, ...text)
      docText = chars.join('')
    },
    getTextAt: (anchor: { charOffset: number }, count: number) =>
      [...docText].slice(anchor.charOffset, anchor.charOffset + count).join(''),
    afterTextInputEdit: (_anchor: unknown, _after: unknown, opts: { insertedText: string }) => {
      edits.push(opts.insertedText)
    },
    executeOperation: vi.fn((op: { kind: string; command: any }) => {
      if (op.kind === 'record') recorded.push(op.command)
    }),
  }

  const charCount = (s: string) => [...s].length
  const createCommand = (mode: string, anchor: unknown, text: string) => ({ mode, anchor, text })

  return {
    ih,
    textarea,
    doc,
    win,
    recorded,
    edits,
    getDocText: () => docText,
    getCaret: () => caret,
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
    expect(env.recorded).toEqual([
      {
        mode: 'body',
        anchor: { sectionIndex: 0, paragraphIndex: 0, charOffset: 0 },
        text: '한글',
      },
    ])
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
