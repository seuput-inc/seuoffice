import { createElement } from 'react'
import { flushSync } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { FormLayer, widgetsFromAnnotations } from '../src/renderer/FormLayer'
import { NoteMarginColumn } from '../src/renderer/NoteMargin'

function mount() {
  const host = document.createElement('div')
  document.body.append(host)
  const root = createRoot(host)
  return { host, root }
}

afterEach(() => {
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('keeps the note draft through IME cancellation and confirmation', () => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  const { host, root } = mount()
  const cancel = vi.fn()
  const confirm = vi.fn()
  const noop = () => {}
  flushSync(() =>
    root.render(
      createElement(NoteMarginColumn, {
        width: 250,
        threads: [],
        draft: { placementKey: '1', origIdx: 0, pinX: 10, pinY: 20, color: [1, 1, 0] },
        activeKey: null,
        author: '',
        lang: 'ko',
        readOnly: false,
        t: (key) => key,
        onActivate: noop,
        onReply: noop,
        editingKey: null,
        editingText: '',
        onEditStart: noop,
        onEditChange: noop,
        onEditCancel: noop,
        onEditSubmit: noop,
        onDeleteItem: noop,
        onClose: noop,
        onDraftConfirm: confirm,
        onDraftCancel: cancel,
      }),
    ),
  )
  const draft = host.querySelector('textarea')!
  const press = (key: string, isComposing: boolean) =>
    draft.dispatchEvent(
      new KeyboardEvent('keydown', { key, ctrlKey: key === 'Enter', isComposing, bubbles: true }),
    )
  press('Escape', true)
  press('Enter', true)
  expect(cancel).not.toHaveBeenCalled()
  expect(confirm).not.toHaveBeenCalled()
  press('Escape', false)
  expect(cancel).toHaveBeenCalledOnce()
  root.unmount()
})

it('only blurs a date field on a non-composing Enter', () => {
  const { host, root } = mount()
  const widgets = widgetsFromAnnotations([
    {
      subtype: 'Widget',
      fieldType: 'Tx',
      fieldName: 'date',
      rect: [10, 20, 110, 40],
      actions: { Keystroke: ['AFDate_KeystrokeEx("dd/mm/yyyy");'] },
    },
  ])
  flushSync(() =>
    root.render(
      createElement(FormLayer, {
        widgets,
        geom: { pw: 612, ph: 792, rot: 0 },
        scale: 1,
        edits: new Map(),
        signatureLabel: 'Sign',
        onEdit: () => {},
      }),
    ),
  )
  const field = host.querySelector('input')!
  field.focus()
  const enter = (isComposing: boolean) =>
    field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, isComposing }))
  enter(true)
  expect(document.activeElement).toBe(field)
  enter(false)
  expect(document.activeElement).not.toBe(field)
  root.unmount()
})
