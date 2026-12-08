/**
 * Pending selection-scoped edits, shown above the composer. Rows resolve
 * their anchors against the live document on every render.
 */
import { useMemo } from 'react'
import type { ReactElement } from 'react'
import type { Editor } from '@tiptap/core'
import {
  EditQueueCard as SharedEditQueueCard,
  createEditQueueLabels,
  type EditQueueRow,
} from '@seuoffice/ui'
import { useI18n } from '../i18n/locale'
import {
  EDIT_INSTRUCTION_MAX,
  EDIT_QUEUE_MAX,
  resolveQueueItem,
  truncate,
  type EditQueueItem,
} from './edit-queue'

interface Props {
  items: EditQueueItem[]
  editor: Editor
  busy: boolean
  onEditInstruction: (qid: string, instruction: string) => void
  onRemove: (qid: string) => void
  onDiscardAll: () => void
  onSend: () => void
  /** scroll to the anchored passage and select it */
  onFocus: (qid: string) => void
}

export function EditQueueCard({
  items,
  editor,
  busy,
  onEditInstruction,
  onRemove,
  onDiscardAll,
  onSend,
  onFocus,
}: Props): ReactElement | null {
  const { lang } = useI18n()
  const labels = useMemo(() => createEditQueueLabels(lang, EDIT_QUEUE_MAX), [lang])

  if (items.length === 0) return null

  const rows: EditQueueRow[] = items.map((item) => {
    const resolved = resolveQueueItem(editor, item)
    const excerpt = resolved.target?.excerpt ?? item.capturedText
    return {
      id: item.qid,
      instruction: item.instruction,
      targetLabel: excerpt ? truncate(excerpt, 24) : undefined,
      stale: resolved.target === null,
    }
  })

  return (
    <SharedEditQueueCard
      rows={rows}
      labels={labels}
      busy={busy}
      maxInstructionLength={EDIT_INSTRUCTION_MAX}
      onEditInstruction={onEditInstruction}
      onRemove={onRemove}
      onDiscardAll={onDiscardAll}
      onSend={onSend}
      onFocus={onFocus}
    />
  )
}
