/**
 * Anchored "Ask AI" popover opened from the selection markup bar — thin PDF
 * wrapper over `@seuoffice/ui`'s shared `AiAskPopover`.
 */
import type { ReactElement } from 'react'
import { AiAskPopover as SharedAiAskPopover, type AiAskChip } from '@seuoffice/ui'
import { useI18n, type StringKey } from './i18n/locale'

export interface AskAnchorRect {
  left: number
  top: number
  right: number
  bottom: number
}

const READ_CHIPS: StringKey[] = ['aiChipExplain', 'aiChipTranslate', 'aiChipSummarizePassage']

/** Chips answered by a passage card instead of chat (reading-assist spec 4.2) */
const CARD_CHIPS: Partial<Record<StringKey, 'explain' | 'translate'>> = {
  aiChipExplain: 'explain',
  aiChipTranslate: 'translate',
}

export function AiAskPopover({
  rect,
  excerpt,
  readOnly,
  onSend,
  onCard,
  onClose,
}: {
  rect: AskAnchorRect
  excerpt: string
  /** encrypted documents hide the edit-oriented chip */
  readOnly: boolean
  onSend: (text: string) => void
  /** explain / translate chips: answer with a passage card; absent -> they fill the input */
  onCard?: (kind: 'explain' | 'translate') => void
  onClose: () => void
}): ReactElement | null {
  const { t } = useI18n()
  const chipKeys = readOnly ? READ_CHIPS : [...READ_CHIPS, 'aiChipRewritePassage' as StringKey]
  const shortExcerpt = excerpt.replace(/\s+/g, ' ').trim()
  const subtitle = shortExcerpt.length > 60 ? `${shortExcerpt.slice(0, 60)}…` : shortExcerpt

  const chips: AiAskChip[] = chipKeys.map((key) => {
    const card = onCard ? CARD_CHIPS[key] : undefined
    return {
      id: key,
      label: t(key),
      ...(card ? { onClick: () => onCard?.(card) } : {}),
    }
  })

  return (
    <SharedAiAskPopover
      rect={rect}
      title={t('aiAskTitle')}
      {...(subtitle ? { subtitle } : {})}
      placeholder={t('aiAskPlaceholder')}
      closeLabel={t('noteClose')}
      chips={chips}
      primaryAction={{ label: t('aiSend'), onClick: onSend }}
      onClose={onClose}
      trapFocus={false}
    />
  )
}
