/** @vitest-environment jsdom */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  AiEmptyState,
  AiReplyToolbar,
  AiScopeBar,
  AiToolStepList,
  AiVersionsBar,
  ComposerAttachments,
  IconNewChat,
  IconSave,
  OfficeAiPanel,
  pinnedStroke,
} from '../src/index'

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

describe('OfficeAiPanel & AI sub-primitives', () => {
  it('renders panel shell, resizer, header actions, empty state, and composer slot', () => {
    const onNewChat = vi.fn()
    const onCollapse = vi.fn()
    const onSelectStarter = vi.fn()

    act(() => {
      root.render(
        createElement(
          OfficeAiPanel,
          {
            rootClassName: 'ai-panel',
            lang: 'ko',
            showNewChat: true,
            newChatLabel: '새 대화',
            onNewChat,
            collapseLabel: '패널 접기',
            onCollapse,
            onStartResize: () => {},
            betweenLogAndComposer: createElement(AiVersionsBar, {
              title: '최근 AI 변경',
              versions: [{ id: 'v1', label: '요약 작성', timeText: '1m ago' }],
              rollbackLabel: '되돌리기',
              onRollback: () => {},
            }),
            composer: createElement('div', { 'data-testid': 'composer' }, 'composer'),
          },
          createElement(AiEmptyState, {
            title: 'AI 도우미',
            body: '무엇을 도와드릴까요?',
            starters: [{ label: '요약', prompt: '문서를 요약해 주세요.' }],
            onSelectStarter,
          }),
        ),
      )
    })

    expect(host.querySelector('aside.ai-panel')).not.toBeNull()
    expect(host.querySelector('.ai-panel-resizer')).not.toBeNull()
    expect(host.querySelector('.ai-panel-title')).not.toBeNull()
    expect(host.querySelector('[data-testid="composer"]')).not.toBeNull()
    expect(host.querySelector('.ai-versions')).not.toBeNull()

    const newBtn = host.querySelector('button[aria-label="새 대화"]') as HTMLButtonElement
    const collapseBtn = host.querySelector('button[aria-label="패널 접기"]') as HTMLButtonElement
    const starterBtn = host.querySelector('button.ai-starter') as HTMLButtonElement

    act(() => {
      newBtn.click()
      collapseBtn.click()
      starterBtn.click()
    })

    expect(onNewChat).toHaveBeenCalledTimes(1)
    expect(onCollapse).toHaveBeenCalledTimes(1)
    expect(onSelectStarter).toHaveBeenCalledWith('문서를 요약해 주세요.')
  })

  it('renders AiToolStepList with expandable step outputs, AiReplyToolbar, AiScopeBar, and ComposerAttachments', () => {
    const onCopy = vi.fn()
    const onRegenerate = vi.fn()
    const onRollback = vi.fn()
    const onClear = vi.fn()
    const onRemove = vi.fn()

    act(() => {
      root.render(
        createElement(
          'div',
          null,
          createElement(AiToolStepList, {
            lang: 'en',
            tools: [
              { name: 'search', summary: 'Searched web', output: 'Result line 1' },
              { name: 'read', summary: 'Failed read', isError: true, output: '404' },
            ],
          }),
          createElement(AiReplyToolbar, {
            copyLabel: 'Copy reply',
            copiedLabel: 'Copied',
            onCopy,
            regenerateLabel: 'Regenerate',
            onRegenerate,
            rollbackLabel: 'Undo',
            onRollback,
          }),
          createElement(AiScopeBar, {
            hint: 'Scope',
            label: 'Paragraph 2',
            previewText: 'Selected excerpt',
            clearLabel: 'Clear',
            onClear,
          }),
          createElement(ComposerAttachments, {
            atts: [{ path: '/a/spec.pdf', name: 'spec.pdf', ext: 'pdf', sizeBytes: 2048 }],
            previews: {},
            removeLabel: 'Remove',
            onRemove,
          }),
          createElement(IconNewChat, { size: 16 }),
          createElement(IconSave, { size: 20 }),
        ),
      )
    })

    const summaryBtn = host.querySelector('.ai-work-group-summary') as HTMLButtonElement
    expect(summaryBtn.textContent).toContain('Worked · 2 steps')

    act(() => summaryBtn.click())
    expect(host.querySelector('.ai-work-group-body.open')).not.toBeNull()

    const firstTitle = host.querySelector('.ai-step-title.clickable') as HTMLElement
    act(() => firstTitle.click())
    expect(host.querySelector('.ai-tool-output-pre')?.textContent).toBe('Result line 1')

    act(() => {
      ;(host.querySelector('button[aria-label="Copy reply"]') as HTMLButtonElement).click()
      ;(host.querySelector('button[aria-label="Regenerate"]') as HTMLButtonElement).click()
      ;(host.querySelector('.ai-rollback-btn') as HTMLButtonElement).click()
      ;(host.querySelector('.ai-scope-clear') as HTMLButtonElement).click()
      ;(host.querySelector('.ai-attachment-thumb-remove') as HTMLButtonElement).click()
    })

    expect(onCopy).toHaveBeenCalledTimes(1)
    expect(onRegenerate).toHaveBeenCalledTimes(1)
    expect(onRollback).toHaveBeenCalledTimes(1)
    expect(onClear).toHaveBeenCalledTimes(1)
    expect(onRemove).toHaveBeenCalledWith('/a/spec.pdf')
    expect(pinnedStroke(20)).toBeCloseTo(1.2, 5)
  })
})
