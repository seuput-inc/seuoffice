import {
  MindMapCard as SharedMindMapCard,
  type MindMapCardProps as SharedProps,
} from '@seuoffice/ui'
import { useI18n } from '../i18n/locale'

type MindMapCardProps = Pick<SharedProps, 'tree' | 'onAsk' | 'onJumpBlock' | 'onInsert'>

export function MindMapCard(props: MindMapCardProps) {
  const { lang } = useI18n()
  return <SharedMindMapCard {...props} lang={lang} wheelZoomRequiresModifier={false} />
}
