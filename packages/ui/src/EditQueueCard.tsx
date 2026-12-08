import { useState } from 'react'
import { EDIT_INSTRUCTION_MAX } from '@seuoffice/agent-core/edit-queue'
import { IconChevronDown, IconClose, IconPencil } from './icons'
import type { EditQueueCardLabels } from './strings-edit-queue'

export interface EditQueueRow {
  readonly id: string
  readonly instruction: string
  /** Optional target excerpt shown in `.ai-queue-target` before the instruction. */
  readonly targetLabel?: string
  /** Optional location badge shown in `.ai-queue-page` (e.g. "Slide 3"). */
  readonly pageLabel?: string
  /** True when the anchor no longer resolves in the live document. */
  readonly stale?: boolean
  /** Optional per-row stale tooltip (defaults to `labels.orphanTip`). */
  readonly staleTip?: string
}

export interface EditQueueCardProps {
  readonly rows: readonly EditQueueRow[]
  readonly labels: EditQueueCardLabels
  readonly busy: boolean
  /** Max instruction length in inline edit input (default `500`). */
  readonly maxInstructionLength?: number
  /** Collapse automatically when `rows.length >= autoCollapseFrom` (default `4`). */
  readonly autoCollapseFrom?: number
  /** Override send disabled state (defaults to `busy || liveCount === 0`). */
  readonly sendDisabled?: boolean
  /** Override count passed to `labels.sendLabel` (defaults to non-stale row count). */
  readonly sendCount?: number
  readonly onEditInstruction: (id: string, instruction: string) => void
  readonly onRemove: (id: string) => void
  readonly onDiscardAll: () => void
  readonly onSend: () => void
  readonly onFocus: (id: string) => void
}

const DEFAULT_AUTO_COLLAPSE_FROM = 4

/**
 * Shared pre-send queued-edit card displayed above the AI composer (docs,
 * markdown, html, slides). Consumes pre-resolved rows so `@seuoffice/ui` stays
 * free of TipTap / ParseMap / pptx-render dependencies.
 */
export function EditQueueCard({
  rows,
  labels,
  busy,
  maxInstructionLength = EDIT_INSTRUCTION_MAX,
  autoCollapseFrom = DEFAULT_AUTO_COLLAPSE_FROM,
  sendDisabled,
  sendCount,
  onEditInstruction,
  onRemove,
  onDiscardAll,
  onSend,
  onFocus,
}: EditQueueCardProps) {
  const [manualFold, setManualFold] = useState<boolean | null>(null)
  const [editingId, setEditingId] = useState<string | null>(null)
  const [draft, setDraft] = useState('')
  const [confirmDiscard, setConfirmDiscard] = useState(false)

  if (rows.length === 0) return null

  const folded = manualFold ?? rows.length >= autoCollapseFrom
  const liveCount = rows.filter((r) => !r.stale).length
  const effectiveSendCount = sendCount ?? liveCount
  const effectiveSendDisabled = sendDisabled ?? (busy || liveCount === 0)

  return (
    <div className="ai-queue">
      <div className="ai-queue-head">
        <span className="ai-queue-title">{labels.title}</span>
        <span className="ai-queue-count">{labels.countText(rows.length)}</span>
        <button
          type="button"
          className={`ai-queue-fold${folded ? ' folded' : ''}`}
          onClick={() => setManualFold(!folded)}
          aria-expanded={!folded}
        >
          <IconChevronDown size={14} />
        </button>
      </div>
      {!folded && (
        <>
          <div className="ai-queue-hint">{labels.hint}</div>
          <ol className="ai-queue-list">
            {rows.map((row, index) => (
              <li
                key={row.id}
                className={`ai-queue-row${row.stale ? ' stale' : ''}`}
                data-tip={row.stale ? (row.staleTip ?? labels.orphanTip) : undefined}
                onClick={() => {
                  if (editingId !== row.id && !row.stale) onFocus(row.id)
                }}
              >
                <span className="ai-queue-ord">{index + 1}</span>
                {row.pageLabel && <span className="ai-queue-page">{row.pageLabel}</span>}
                {editingId === row.id ? (
                  <input
                    className="ai-queue-edit-input"
                    value={draft}
                    autoFocus
                    maxLength={maxInstructionLength}
                    onChange={(e) => setDraft(e.target.value)}
                    onBlur={() => {
                      const next = draft.trim()
                      if (next) onEditInstruction(row.id, next)
                      setEditingId(null)
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                        e.preventDefault()
                        e.currentTarget.blur()
                      } else if (e.key === 'Escape') {
                        e.preventDefault()
                        setEditingId(null)
                      }
                    }}
                  />
                ) : (
                  <span className="ai-queue-text" title={row.instruction}>
                    {row.targetLabel && <span className="ai-queue-target">{row.targetLabel}</span>}
                    {row.instruction}
                  </span>
                )}
                <span className="ai-queue-row-actions" onClick={(e) => e.stopPropagation()}>
                  <button
                    type="button"
                    className="ai-queue-row-btn"
                    data-tip={labels.editRowLabel}
                    aria-label={labels.editRowLabel}
                    disabled={busy}
                    onClick={() => {
                      setDraft(row.instruction)
                      setEditingId(row.id)
                    }}
                  >
                    <IconPencil size={13} />
                  </button>
                  <button
                    type="button"
                    className="ai-queue-row-btn"
                    data-tip={labels.removeRowLabel}
                    aria-label={labels.removeRowLabel}
                    disabled={busy}
                    onClick={() => onRemove(row.id)}
                  >
                    <IconClose size={13} />
                  </button>
                </span>
              </li>
            ))}
          </ol>
        </>
      )}
      <div className="ai-queue-foot">
        {confirmDiscard ? (
          <>
            <span className="ai-queue-confirm">{labels.discardConfirmText(rows.length)}</span>
            <button
              type="button"
              className="ai-queue-discard"
              onClick={() => setConfirmDiscard(false)}
            >
              {labels.cancelLabel}
            </button>
            <button
              type="button"
              className="ai-queue-send"
              onClick={() => {
                setConfirmDiscard(false)
                onDiscardAll()
              }}
            >
              {labels.discardLabel}
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              className="ai-queue-discard"
              disabled={busy}
              onClick={() => setConfirmDiscard(true)}
            >
              {labels.discardLabel}
            </button>
            <button
              type="button"
              className="ai-queue-send"
              disabled={effectiveSendDisabled}
              onClick={onSend}
            >
              {labels.sendLabel(effectiveSendCount)}
            </button>
          </>
        )}
      </div>
    </div>
  )
}
