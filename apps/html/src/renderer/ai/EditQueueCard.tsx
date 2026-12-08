/**
 * Pending element-scoped edits, shown above the composer. Rows resolve their
 * sids against the live source on every render.
 */
import { useMemo } from 'react'
import type { ReactElement } from 'react'
import {
  EditQueueCard as SharedEditQueueCard,
  createEditQueueLabels,
  type EditQueueRow,
} from '@seuoffice/ui'
import { useI18n } from '../i18n/locale'
import type { ParseMap } from '../document/parse-map'
import {
  EDIT_INSTRUCTION_MAX,
  EDIT_QUEUE_MAX,
  resolveQueueItem,
  truncate,
  type EditQueueItem,
} from './edit-queue'
import { buildProjection } from './redact'

interface Props {
  items: EditQueueItem[]
  text: string
  map: ParseMap
  busy: boolean
  onEditInstruction: (qid: string, instruction: string) => void
  onRemove: (qid: string) => void
  onDiscardAll: () => void
  onSend: () => void
  /** select the anchored element in the preview and source */
  onFocus: (qid: string) => void
}

export function EditQueueCard({
  items,
  text,
  map,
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

  const proj = buildProjection(text, map)
  const rows: EditQueueRow[] = items.map((item) => {
    const resolved = resolveQueueItem(proj, map, item)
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
