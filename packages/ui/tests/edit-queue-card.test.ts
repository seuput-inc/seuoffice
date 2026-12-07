/** @vitest-environment jsdom */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { EditQueueCard, createEditQueueLabels } from '../src/index'

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  ;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

describe('EditQueueCard', () => {
  it('renders rows, ignores focus on stale rows, supports two-step discard, and auto-collapses >= 4', () => {
    const onEdit = vi.fn()
    const onRemove = vi.fn()
    const onDiscardAll = vi.fn()
    const onSend = vi.fn()
    const onFocus = vi.fn()
    const labels = createEditQueueLabels('en', 10)

    act(() => {
      root.render(
        createElement(EditQueueCard, {
          rows: [
            { id: '1', instruction: 'Tighten intro', targetLabel: 'Intro…', pageLabel: 'Slide 1' },
            { id: '2', instruction: 'Orphan edit', stale: true },
          ],
          labels,
          busy: false,
          onEditInstruction: onEdit,
          onRemove,
          onDiscardAll,
          onSend,
          onFocus,
        }),
      )
    })

    expect(host.querySelector('.ai-queue-count')?.textContent).toBe('2/10')
    expect(host.querySelector('.ai-queue-page')?.textContent).toBe('Slide 1')
    expect(host.querySelector('.ai-queue-send')?.textContent).toBe('Send 1')

    const rows = host.querySelectorAll('.ai-queue-row')
    act(() => {
      ;(rows[0] as HTMLElement).click()
      ;(rows[1] as HTMLElement).click()
    })
    expect(onFocus).toHaveBeenCalledTimes(1)
    expect(onFocus).toHaveBeenCalledWith('1')

    act(() => {
      ;(host.querySelector('.ai-queue-discard') as HTMLButtonElement).click()
    })
    expect(host.querySelector('.ai-queue-confirm')).not.toBeNull()
    act(() => {
      ;(host.querySelector('.ai-queue-send') as HTMLButtonElement).click()
    })
    expect(onDiscardAll).toHaveBeenCalledTimes(1)

    act(() => {
      root.render(
        createElement(EditQueueCard, {
          rows: [
            { id: '1', instruction: 'A' },
            { id: '2', instruction: 'B' },
            { id: '3', instruction: 'C' },
            { id: '4', instruction: 'D' },
          ],
          labels: createEditQueueLabels('ko', 10),
          busy: false,
          onEditInstruction: onEdit,
          onRemove,
          onDiscardAll,
          onSend,
          onFocus,
        }),
      )
    })

    expect(host.querySelector('.ai-queue-list')).toBeNull()
    expect(host.querySelector('.ai-queue-fold.folded')).not.toBeNull()
  })
})
