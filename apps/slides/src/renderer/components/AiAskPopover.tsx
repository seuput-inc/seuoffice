/**
 * Anchored Ask-AI trigger and popover for selected slide elements — thin
 * Slides wrapper over `@seuoffice/ui`'s `AiAskPopover` and `AiAskTrigger`.
 */
import type React from 'react'
import { useCallback, useLayoutEffect, useRef, useState } from 'react'
import {
  AiAskPopover as SharedAiAskPopover,
  AiAskTrigger as SharedAiAskTrigger,
} from '@seuoffice/ui'
import { useI18n, type StringKey } from '../i18n/locale'
import {
  EDIT_INSTRUCTION_MAX,
  EDIT_QUEUE_MAX,
  NODE_NOUN_KEY,
  truncate,
  type NodeDescriptor,
} from '../ai/edit-queue'

/** Viewport rect of the anchor (the selection bounding box) */
export interface AnchorRect {
  left: number
  top: number
  right: number
  bottom: number
  /** Band the popover must stay inside — the canvas viewport, so it never covers the ribbon */
  viewTop: number
  viewBottom: number
}

export interface AskTarget {
  /** Anchor id handed to the model (durable when the element has one) */
  id: string
  sourceId: string
  desc: NodeDescriptor
}

interface Props {
  targets: AskTarget[]
  /** Pre-filled when re-opening on an element that already carries a queued edit */
  initialText?: string
  /** Re-measured on scroll/zoom; null hides the popover (element scrolled out of the deck) */
  getAnchorRect: () => AnchorRect | null
  onSubmit: (text: string) => void
  onCancel: () => void
  /** Run the instruction right away as a normal selection-scoped request (new asks only) */
  onSendNow?: (text: string) => void
  /** Disables "Add to queue" only; sending now never touches the queue */
  queueFull?: boolean
}

const EDGE = 8

/** Floating Ask AI chip that follows the selected element(s), matching Docs. */
export function AiAskTrigger({
  getAnchorRect,
  onOpen,
}: {
  getAnchorRect: () => AnchorRect | null
  onOpen: () => void
}): React.JSX.Element | null {
  const { t } = useI18n()
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null)
  const btnRef = useRef<HTMLButtonElement>(null)
  const pointerDownRef = useRef(false)

  useLayoutEffect(() => {
    const update = () => {
      const rect = pointerDownRef.current ? null : getAnchorRect()
      if (!rect) {
        setPos(null)
        return
      }
      const w = btnRef.current?.offsetWidth ?? 96
      const h = btnRef.current?.offsetHeight ?? 32
      const bottom = Math.min(rect.viewBottom, window.innerHeight)
      setPos({
        left: Math.min(rect.right + 6, window.innerWidth - w - EDGE),
        top: Math.min(rect.bottom + 4, bottom - h - EDGE),
      })
    }
    update()
    const onPointerDown = (event: PointerEvent) => {
      if (btnRef.current?.contains(event.target as Node)) return
      pointerDownRef.current = true
      setPos(null)
    }
    const onPointerUp = () => {
      pointerDownRef.current = false
      update()
    }
    const scroller = document.querySelector('.stage-wrap')
    scroller?.addEventListener('scroll', update, { passive: true })
    window.addEventListener('resize', update)
    document.addEventListener('pointerdown', onPointerDown, true)
    document.addEventListener('pointerup', onPointerUp, true)
    document.addEventListener('pointercancel', onPointerUp, true)
    return () => {
      scroller?.removeEventListener('scroll', update)
      window.removeEventListener('resize', update)
      document.removeEventListener('pointerdown', onPointerDown, true)
      document.removeEventListener('pointerup', onPointerUp, true)
      document.removeEventListener('pointercancel', onPointerUp, true)
    }
  }, [getAnchorRect])

  if (!pos) return null
  return <SharedAiAskTrigger buttonRef={btnRef} pos={pos} label={t('aiAskBtn')} onOpen={onOpen} />
}

/** At most four suggestions, keyed by what is selected; each fills the input rather than submitting */
function chipKeys(targets: AskTarget[]): StringKey[] {
  if (targets.length !== 1) return ['aiChipUnify', 'aiChipRecolor']
  const only = targets[0]!.desc
  switch (only.type) {
    case 'picture':
      return ['aiChipReplaceImage', 'aiChipRemoveBg', 'aiChipRecolor']
    case 'table':
      return ['aiChipTableEdit', 'aiChipRecolor', 'aiChipPolish']
    case 'chart':
      return ['aiChipChartType', 'aiChipRecolor']
    case 'group':
      return ['aiChipUnify', 'aiChipRecolor']
    default:
      return only.text
        ? ['aiChipPolish', 'aiChipShorten', 'aiChipExpand', 'aiChipVerify']
        : ['aiChipRecolor']
  }
}

export function AiAskPopover({
  targets,
  initialText,
  getAnchorRect,
  onSubmit,
  onCancel,
  onSendNow,
  queueFull,
}: Props): React.JSX.Element | null {
  const { t } = useI18n()
  const queueBlocked = Boolean(queueFull && onSendNow)
  const noun = t(NODE_NOUN_KEY[targets[0]?.desc.type ?? 'shape'])
  const preview = targets.length === 1 ? targets[0]!.desc.text : undefined

  const handleOutside = useCallback(
    (trimmed: string) => {
      if (trimmed && !queueBlocked) onSubmit(trimmed)
      else onCancel()
    },
    [onSubmit, onCancel, queueBlocked],
  )

  return (
    <SharedAiAskPopover
      getAnchorRect={getAnchorRect}
      scrollContainer=".stage-wrap"
      title={
        targets.length === 1
          ? t('aiAskTitle', { label: noun })
          : t('aiAskTitleMulti', { count: targets.length })
      }
      {...(preview ? { subtitle: truncate(preview, 60) } : {})}
      {...(initialText !== undefined ? { initialText } : {})}
      placeholder={t('aiAskPlaceholder')}
      closeLabel={t('paneCancel')}
      maxLength={EDIT_INSTRUCTION_MAX}
      chips={chipKeys(targets).map((key) => ({ id: key, label: t(key) }))}
      primaryAction={
        onSendNow
          ? {
              label: t('aiAskQueue'),
              disabled: Boolean(queueFull),
              ...(queueFull ? { tooltip: t('aiAskQueueFull', { max: EDIT_QUEUE_MAX }) } : {}),
              onClick: onSubmit,
            }
          : {
              label: t('aiAskConfirm'),
              onClick: onSubmit,
            }
      }
      secondaryAction={
        onSendNow
          ? { label: t('aiAskSendNow'), requireText: true, onClick: onSendNow }
          : { label: t('paneCancel'), onClick: () => onCancel() }
      }
      {...(onSendNow ? { onEnterFallback: onSendNow } : {})}
      onClose={onCancel}
      onOutsideDismiss={handleOutside}
      gap={10}
    />
  )
}
