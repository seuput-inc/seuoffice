/**
 * Picture Format dialogs: remove background (tolerance cutout) + crop.
 * Thin wrappers around `@seuoffice/ui`'s shared `CutoutDialog` and `CropDialog`.
 */
import { useMemo } from 'react'
import {
  CropDialog as SharedCropDialog,
  CutoutDialog as SharedCutoutDialog,
  type ImageDialogLabels,
} from '@seuoffice/ui'
import { useI18n } from '../i18n/locale'

const PREVIEW_MAX = 520

export function fitCropPreview(
  naturalWidth: number,
  naturalHeight: number,
  maxWidth = PREVIEW_MAX,
  maxHeight = PREVIEW_MAX,
): { w: number; h: number } {
  const scale = Math.min(1, maxWidth / naturalWidth, maxHeight / naturalHeight)
  return {
    w: Math.max(1, Math.round(naturalWidth * scale)),
    h: Math.max(1, Math.round(naturalHeight * scale)),
  }
}

function usePictureDialogLabels(): ImageDialogLabels {
  const { t } = useI18n()
  return useMemo(
    () => ({
      cancel: t('ribbonCancel'),
      apply: t('ribbonApply'),
      applying: t('ribbonProcessing'),
      loading: t('ribbonLoading'),
      loadFailed: t('ribbonImageLoadFail'),
      processFailed: t('ribbonImageProcessFail'),
      cutoutTitle: t('ribbonRemoveBg'),
      tolerance: t('ribbonCutoutTolerance'),
      cutoutHint: (pct: number) => t('ribbonCutoutHint', { pct }),
      cropTitle: t('ribbonCrop'),
      cropHint: t('ribbonCropHint'),
    }),
    [t],
  )
}

interface CutoutProps {
  dataUrl: string
  /** Apply: the background-removed PNG dataUrl (with alpha channel) */
  onApply: (pngDataUrl: string) => void
  onCancel: () => void
}

export function CutoutDialog({ dataUrl, onApply, onCancel }: CutoutProps) {
  const labels = usePictureDialogLabels()
  return (
    <SharedCutoutDialog
      image={dataUrl}
      labels={labels}
      onApply={(base64) => onApply(`data:image/png;base64,${base64}`)}
      onCancel={onCancel}
    />
  )
}

interface CropProps {
  dataUrl: string
  /** Apply: the cropped dataUrl */
  onApply: (croppedDataUrl: string) => void
  onCancel: () => void
}

export function CropDialog({ dataUrl, onApply, onCancel }: CropProps) {
  const { lang } = useI18n()
  const labels = usePictureDialogLabels()
  return (
    <SharedCropDialog
      image={dataUrl}
      labels={labels}
      lang={lang}
      onApply={(base64) => onApply(`data:image/png;base64,${base64}`)}
      onCancel={onCancel}
    />
  )
}
