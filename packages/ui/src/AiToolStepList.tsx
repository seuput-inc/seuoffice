import { useEffect, useState, type ReactNode } from 'react'
import type { Lang } from '@seuoffice/i18n'
import { IconChevronDown, IconStepDone, IconStepError, IconStepRunning } from './icons'

export interface AiToolStepItem {
  readonly name: string
  readonly summary: string
  readonly running?: boolean
  readonly isError?: boolean
  readonly output?: string
}

export interface AiToolStepLabels {
  readonly working: string
  readonly workedSteps: (count: number) => string
}

export const AI_TOOL_STEP_LABELS: Record<Lang, AiToolStepLabels> = {
  en: {
    working: 'Working…',
    workedSteps: (n) => `Worked · ${n} steps`,
  },
  ko: {
    working: '작업 중…',
    workedSteps: (n) => `완료 · ${n}단계`,
  },
}

export function AiStepIcon({
  running,
  isError,
}: {
  running?: boolean | undefined
  isError?: boolean | undefined
}) {
  const cls = running ? 'running' : isError ? 'error' : 'done'
  return (
    <span className={`ai-step-icon ${cls}`} aria-hidden>
      {running ? (
        <IconStepRunning size={13} />
      ) : isError ? (
        <IconStepError size={13} />
      ) : (
        <IconStepDone size={13} />
      )}
    </span>
  )
}

export interface AiToolStepListProps<T extends AiToolStepItem = AiToolStepItem> {
  readonly tools: readonly T[]
  readonly lang: Lang
  /** Optional custom summary header overriding "Working…" / "Worked · N steps". */
  readonly summaryLabel?: string
  /** Optional custom detail renderer for an expanded step (defaults to `<pre>`). */
  readonly renderOutput?: (tool: T) => ReactNode
  /** Predicate deciding whether a row is expandable (defaults to `!tool.running && !!tool.output`). */
  readonly hasDetail?: (tool: T) => boolean
  /** Auto-expand the group while any tool is running (default `true`). */
  readonly autoOpenWhileRunning?: boolean
}

/**
 * Collapsible tool-activity timeline rendered inside an assistant turn,
 * replacing the 10 duplicated `ToolChipList` + `StepIcon` implementations.
 */
export function AiToolStepList<T extends AiToolStepItem = AiToolStepItem>({
  tools,
  lang,
  summaryLabel,
  renderOutput,
  hasDetail,
  autoOpenWhileRunning = true,
}: AiToolStepListProps<T>) {
  const anyRunning = tools.some((t) => t.running)
  const [open, setOpen] = useState(autoOpenWhileRunning && anyRunning)
  const [expandedRows, setExpandedRows] = useState<ReadonlySet<number>>(() => new Set())

  useEffect(() => {
    if (autoOpenWhileRunning && anyRunning) setOpen(true)
  }, [autoOpenWhileRunning, anyRunning])

  if (tools.length === 0) return null

  const labels = AI_TOOL_STEP_LABELS[lang] ?? AI_TOOL_STEP_LABELS.en
  const headerText =
    summaryLabel ?? (anyRunning ? labels.working : labels.workedSteps(tools.length))

  const toggleRow = (index: number) => {
    setExpandedRows((prev) => {
      const next = new Set(prev)
      if (next.has(index)) next.delete(index)
      else next.add(index)
      return next
    })
  }

  return (
    <div className="ai-work-group">
      <button
        type="button"
        className={`ai-work-group-summary${anyRunning ? ' running' : ''}`}
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        {anyRunning && (
          <span className="ai-tool-chip-spinner" aria-hidden>
            <IconStepRunning size={13} />
          </span>
        )}
        <span className="ai-work-group-label">{headerText}</span>
        <span className={`ai-tool-chip-caret${open ? ' open' : ''}`} aria-hidden>
          <IconChevronDown size={13} />
        </span>
      </button>
      <div className={`ai-work-group-body${open ? ' open' : ''}`}>
        <div className="ai-work-group-body-inner">
          {tools.map((tool, index) => {
            const expandable = hasDetail ? hasDetail(tool) : !tool.running && Boolean(tool.output)
            const rowOpen = expandedRows.has(index)
            return (
              <div key={`${tool.name}-${index}`} className="ai-step-row">
                <AiStepIcon running={tool.running} isError={tool.isError} />
                <div className="ai-step-content">
                  <div
                    className={`ai-step-title${expandable ? ' clickable' : ''}`}
                    role={expandable ? 'button' : undefined}
                    tabIndex={expandable ? 0 : undefined}
                    onClick={expandable ? () => toggleRow(index) : undefined}
                    onKeyDown={
                      expandable
                        ? (e) => {
                            if (e.key === 'Enter' || e.key === ' ') {
                              e.preventDefault()
                              toggleRow(index)
                            }
                          }
                        : undefined
                    }
                  >
                    {tool.summary}
                  </div>
                  {expandable && rowOpen && (
                    <div className="ai-step-detail">
                      {renderOutput ? (
                        renderOutput(tool)
                      ) : (
                        <div className="ai-tool-output">
                          <pre className="ai-tool-output-pre">{tool.output}</pre>
                        </div>
                      )}
                    </div>
                  )}
                </div>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
