/**
 * Picture cutout (background removal) dialog — thin Slides wrapper over
 * `@seuoffice/ui`'s shared `CutoutDialog`.
 */
import { CutoutDialog as SharedCutoutDialog, type ImageDialogLabels } from '@seuoffice/ui'
import { useEscOverlay } from '../esc-overlay'
import { useI18n } from '../i18n/locale'

interface Props {
  /** Original image dataUrl (full source, without crop) */
  dataUrl: string
  /** Apply: the background-removed PNG dataUrl (with alpha channel) */
  onApply: (pngDataUrl: string) => void
  onCancel: () => void
}

export function CutoutDialog({ dataUrl, onApply, onCancel }: Props) {
  useEscOverlay(true)
  const { t } = useI18n()
  const labels: ImageDialogLabels = {
    cancel: t('paneCancel'),
    apply: t('paneCutoutApply'),
    applying: t('paneCutoutApplying'),
    loading: t('paneCutoutLoading'),
    loadFailed: t('paneCutoutLoadFail'),
    processFailed: t('paneCutoutApplyFail'),
    cutoutTitle: t('paneCutoutTitle'),
    tolerance: t('paneCutoutTolerance'),
    cutoutHint: (pct) => t('paneCutoutHint', { pct }),
    cropTitle: '',
    cropHint: '',
  }
  return (
    <SharedCutoutDialog
      labels={labels}
      image={dataUrl}
      onApply={(pngBase64) => onApply(`data:image/png;base64,${pngBase64}`)}
      onCancel={onCancel}
    />
  )
}
