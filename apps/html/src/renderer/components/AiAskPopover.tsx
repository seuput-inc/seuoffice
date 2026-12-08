/**
 * Anchored input for annotating the selected preview element with one AI edit
 * (slides/docs parity). Mounted at the app root in viewport coordinates: the
 * preview stage zooms its host, so the popover must not live inside it.
 */
import { useMemo } from 'react'
import type { ReactElement } from 'react'
import { AiAskPopover as SharedAiAskPopover, type AiAskChip } from '@seuoffice/ui'
import { useI18n, type StringKey } from '../i18n/locale'
import { EDIT_INSTRUCTION_MAX, EDIT_QUEUE_MAX, truncate } from '../ai/edit-queue'

/** viewport rect of the anchor (the selected element) */
export interface AnchorRect {
  left: number
  top: number
  right: number
  bottom: number
  /** band the popover must stay inside — the preview stage, so it never covers the ribbon */
  viewTop: number
  viewBottom: number
}

export interface AskTarget {
  tag: string
  excerpt: string
}

export type AskMode = { kind: 'new' } | { kind: 'edit'; qid: string }

interface Props {
  target: AskTarget
  mode: AskMode
  initialText?: string
  /** null hides the popover (element gone or scrolled out) */
  getAnchorRect: () => AnchorRect | null
  /** new: add to queue; edit: update the queued instruction */
  onSubmit: (text: string) => void
  onCancel: () => void
  onSendNow: (text: string) => void
  onRemove: () => void
  /** disables "Add to queue" only; sending now never touches the queue */
  queueFull: boolean
}

const TEXT_TAGS = new Set([
  'p',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'li',
  'td',
  'th',
  'blockquote',
  'span',
  'a',
  'strong',
  'em',
  'label',
  'figcaption',
  'caption',
  'dd',
  'dt',
  'summary',
  'button',
])

function chipKeys(target: AskTarget): StringKey[] {
  if (target.tag === 'img' || target.tag === 'picture' || target.tag === 'svg')
    return ['aiChipReplaceImage', 'aiChipRecolor']
  if (target.tag === 'table') return ['aiChipTableEdit', 'aiChipRecolor']
  if (TEXT_TAGS.has(target.tag) && !target.excerpt.startsWith('<'))
    return ['aiChipPolish', 'aiChipShorten', 'aiChipExpand', 'aiChipFixGrammar']
  return ['aiChipUnify', 'aiChipRecolor']
}

export function AiAskPopover({
  target,
  mode,
  initialText,
  getAnchorRect,
  onSubmit,
  onCancel,
  onSendNow,
  onRemove,
  queueFull,
}: Props): ReactElement | null {
  const { t } = useI18n()
  const queueBlocked = queueFull && mode.kind === 'new'

  const chips = useMemo<AiAskChip[]>(
    () => (mode.kind === 'new' ? chipKeys(target).map((key) => ({ id: key, label: t(key) })) : []),
    [mode.kind, target, t],
  )

  return (
    <SharedAiAskPopover
      getAnchorRect={getAnchorRect}
      gap={10}
      title={t(mode.kind === 'edit' ? 'aiAskEditTitle' : 'aiAskTitle')}
      subtitle={`<${target.tag}> ${truncate(target.excerpt, 60)}`}
      initialText={initialText}
      placeholder={t('aiAskPlaceholder')}
      closeLabel={t('aiAskCancel')}
      maxLength={EDIT_INSTRUCTION_MAX}
      chips={chips}
      dismissOnWindowBlur
      primaryAction={
        mode.kind === 'edit'
          ? { label: t('aiAskUpdate'), onClick: onSubmit }
          : {
              label: t('aiAskQueue'),
              disabled: queueFull,
              tooltip: queueFull ? t('aiQueueFullNotice', { max: EDIT_QUEUE_MAX }) : undefined,
              onClick: onSubmit,
            }
      }
      secondaryAction={
        mode.kind === 'edit'
          ? { label: t('elementDelete'), onClick: onRemove }
          : { label: t('aiAskSendNow'), requireText: true, onClick: onSendNow }
      }
      onEnterFallback={queueBlocked ? onSendNow : undefined}
      onClose={onCancel}
      onOutsideDismiss={(value) => {
        if (value && !queueBlocked) onSubmit(value)
        else onCancel()
      }}
    />
  )
}
