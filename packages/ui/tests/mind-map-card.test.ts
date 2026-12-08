/** @vitest-environment jsdom */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MindMapTreeNode } from '@seuoffice/agent-core'
import { MindMapCard } from '../src/MindMapCard'

let host: HTMLDivElement
let root: Root

const SAMPLE_TREE: MindMapTreeNode = {
  label: 'Architecture',
  block: 0,
  children: [
    { label: 'Frontend', block: 2 },
    {
      label: 'Backend',
      children: [{ label: 'Storage' }],
    },
  ],
}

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

describe('MindMapCard', () => {
  it('renders nodes, dispatches onAsk & onJumpBlock, collapses branches, and bakes SVG on insert', () => {
    const onAsk = vi.fn()
    const onJumpBlock = vi.fn()
    const onInsert = vi.fn()

    act(() => {
      root.render(
        createElement(MindMapCard, {
          tree: SAMPLE_TREE,
          lang: 'en',
          onAsk,
          onJumpBlock,
          onInsert,
        }),
      )
    })

    expect(host.querySelector('.ai-mindmap-count')?.textContent).toBe('4 nodes')
    const nodes = host.querySelectorAll('.ai-mindmap-node')
    expect(nodes.length).toBe(4)

    const frontendNode = host.querySelector('.ai-mindmap-node[aria-label="Frontend"]')!
    expect(frontendNode).not.toBeNull()
    act(() => {
      frontendNode.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    })
    expect(onAsk).toHaveBeenCalledWith('Frontend')

    const frontendBadge = frontendNode.querySelector('.ai-mindmap-badge')!
    act(() => {
      frontendBadge.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    })
    expect(onJumpBlock).toHaveBeenCalledWith(2)
    expect(onAsk).toHaveBeenCalledTimes(1)

    const rootToggle = host.querySelector('.ai-mindmap-node.root .ai-mindmap-toggle')!
    act(() => {
      rootToggle.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    })
    expect(host.querySelectorAll('.ai-mindmap-node').length).toBe(1)

    const insertBtn = host.querySelector(
      'button[aria-label="Insert into document"]',
    ) as HTMLButtonElement
    act(() => insertBtn.click())
    expect(onInsert).toHaveBeenCalledTimes(1)
    const [svg, size] = onInsert.mock.calls[0]!
    expect(svg).toContain('xmlns="http://www.w3.org/2000/svg"')
    expect(svg).toContain('fill="#ffffff"')
    expect(size.width).toBeGreaterThan(0)
    expect(size.height).toBeGreaterThan(0)
  })
})
