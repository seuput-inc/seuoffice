/**
 * Pending element-scoped edits shown above the composer — thin Slides wrapper
 * over `@seuoffice/ui`'s shared `EditQueueCard`.
 */
import type React from 'react'
import type { RenderSlide } from '@seuoffice/pptx-render'
import {
  EditQueueCard as SharedEditQueueCard,
  type EditQueueCardLabels,
  type EditQueueRow,
} from '@seuoffice/ui'
import { useI18n } from '../i18n/locale'
import {
  describeNode,
  EDIT_INSTRUCTION_MAX,
  NODE_NOUN_KEY,
  resolveQueueItem,
  truncate,
  type EditQueueItem,
} from './edit-queue'

interface Props {
  items: EditQueueItem[]
  slides: RenderSlide[]
  busy: boolean
  onEditInstruction: (key: string, instruction: string) => void
  onRemove: (key: string) => void
  onDiscardAll: () => void
  onSend: () => void
  /** Jump to the page carrying this item and select its elements */
  onFocus: (key: string) => void
}

export function EditQueueCard({
  items,
  slides,
  busy,
  onEditInstruction,
  onRemove,
  onDiscardAll,
  onSend,
  onFocus,
}: Props): React.JSX.Element | null {
  const { t } = useI18n()
  if (items.length === 0) return null

  const rows: EditQueueRow[] = items.map((item) => {
    const resolved = resolveQueueItem(slides, item)
    const page = (resolved.ok ? resolved.slideIndex : item.slideIndex) + 1
    const summary = resolved.ok
      ? resolved.nodes
          .map((n) => {
            const desc = describeNode(n)
            return desc.text ? truncate(desc.text, 24) : t(NODE_NOUN_KEY[desc.type])
          })
          .join(' / ')
      : ''
    return {
      id: item.key,
      instruction: item.instruction,
      pageLabel: t('aiScopeSlide', { n: page }),
      ...(summary ? { targetLabel: summary } : {}),
      stale: !resolved.ok,
    }
  })

  const labels: EditQueueCardLabels = {
    title: t('aiQueueTitle'),
    countText: (count) => t('aiQueueCount', { count }),
    hint: t('aiQueueHint'),
    editRowLabel: t('aiQueueRowEdit'),
    removeRowLabel: t('appCtxDelete'),
    discardLabel: t('aiQueueDiscard'),
    cancelLabel: t('paneCancel'),
    discardConfirmText: (count) => t('aiQueueDiscardConfirm', { count }),
    sendLabel: (count) => t('aiQueueSend', { count }),
  }

  return (
    <SharedEditQueueCard
      rows={rows}
      labels={labels}
      busy={busy}
      maxInstructionLength={EDIT_INSTRUCTION_MAX}
      sendDisabled={busy}
      sendCount={items.length}
      onEditInstruction={onEditInstruction}
      onRemove={onRemove}
      onDiscardAll={onDiscardAll}
      onSend={onSend}
      onFocus={onFocus}
    />
  )
}
