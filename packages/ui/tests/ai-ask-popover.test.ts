/** @vitest-environment jsdom */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { AiAskPopover, AiAskTrigger, computeAskPopoverPosition } from '../src/AiAskPopover'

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

describe('computeAskPopoverPosition', () => {
  it('places below anchor by default, flips above near bottom, and clamps horizontally', () => {
    const below = computeAskPopoverPosition(
      { left: 100, top: 100, right: 200, bottom: 120 },
      { width: 340, height: 150 },
      { width: 1000, height: 800 },
    )
    expect(below).toEqual({ left: 100, top: 128 })

    const flipped = computeAskPopoverPosition(
      { left: 900, top: 700, right: 980, bottom: 720 },
      { width: 340, height: 150 },
      { width: 1000, height: 800 },
    )
    expect(flipped.left).toBe(652)
    expect(flipped.top).toBe(542)
  })
})

describe('AiAskPopover & AiAskTrigger', () => {
  it('fills quick chips, submits primary action, and closes on Escape', () => {
    const onPrimary = vi.fn()
    const onFallback = vi.fn()
    const onClose = vi.fn()
    const onOpen = vi.fn()

    act(() => {
      root.render(
        createElement(
          'div',
          null,
          createElement(AiAskTrigger, { pos: { left: 10, top: 20 }, label: 'Ask AI', onOpen }),
          createElement(AiAskPopover, {
            rect: { left: 50, top: 60, right: 150, bottom: 80 },
            title: 'Ask AI',
            subtitle: 'Selected text',
            placeholder: 'Describe edit…',
            closeLabel: 'Close',
            chips: [{ id: 'fix', label: 'Fix grammar', fillText: 'Fix grammar and spelling' }],
            primaryAction: { label: 'Add to queue', onClick: onPrimary },
            secondaryAction: { label: 'Send now', requireText: true, onClick: onFallback },
            onClose,
          }),
        ),
      )
    })

    act(() => {
      ;(host.querySelector('.ai-ask-trigger') as HTMLButtonElement).click()
    })
    expect(onOpen).toHaveBeenCalledTimes(1)

    act(() => {
      ;(host.querySelector('.ai-ask-chip') as HTMLButtonElement).click()
    })
    const input = host.querySelector('.ai-ask-pop-input') as HTMLInputElement
    expect(input.value).toBe('Fix grammar and spelling')

    act(() => {
      ;(host.querySelector('.ai-ask-confirm') as HTMLButtonElement).click()
    })
    expect(onPrimary).toHaveBeenCalledWith('Fix grammar and spelling')

    act(() => {
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    })
    expect(onClose).toHaveBeenCalledTimes(1)
  })
})
