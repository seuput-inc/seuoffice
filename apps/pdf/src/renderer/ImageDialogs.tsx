/**
 * Image pixel-edit dialogs (remove background + crop) — thin PDF wrappers
 * over `@seuoffice/ui`'s shared `CutoutDialog` and `CropDialog`.
 */
import type { ReactElement, ReactNode } from 'react'
import {
  CropDialog as SharedCropDialog,
  CutoutDialog as SharedCutoutDialog,
  cropImagePng,
  type ImageDialogLabels,
} from '@seuoffice/ui'
import type { CropFractions } from './image-bake'
import { useI18n, type TFunc } from './i18n/locale'

export { cropImagePng }

const toDataUrl = (b64: string): string => `data:image/png;base64,${b64}`

function imageLabels(t: TFunc, cropTitle?: string): ImageDialogLabels {
  return {
    cancel: t('cancel'),
    apply: t('imageApply'),
    applying: t('imageProcessing'),
    loading: t('imageLoading'),
    loadFailed: t('imageLoadFail'),
    processFailed: t('imageProcessFail'),
    cutoutTitle: t('imageCutout'),
    tolerance: t('imageCutoutTolerance'),
    cutoutHint: (pct) => t('imageCutoutHint', { pct }),
    cropTitle: cropTitle ?? t('imageCrop'),
    cropHint: t('imageCropHint'),
  }
}

export function CutoutDialog({
  t,
  image,
  onApply,
  onCancel,
}: {
  t: TFunc
  /** Source pixels (base64 PNG, no data: prefix) */
  image: string
  /** Apply: background-removed PNG (base64) */
  onApply: (png: string) => void
  onCancel: () => void
}): ReactElement {
  return (
    <SharedCutoutDialog
      labels={imageLabels(t)}
      image={toDataUrl(image)}
      onApply={onApply}
      onCancel={onCancel}
    />
  )
}

export function CropDialog({
  t,
  image,
  onApply,
  onCancel,
  title,
  extraFooter,
}: {
  t: TFunc
  /** Source pixels (base64 PNG, no data: prefix) */
  image: string
  /** Apply: cropped PNG (base64) + kept-region fractions (for the footprint shrink) */
  onApply: (png: string, crop: CropFractions) => void
  onCancel: () => void
  /** Dialog title; defaults to the image-crop label */
  title?: string
  /** Extra controls rendered between the hint and the action buttons (e.g. a scope checkbox) */
  extraFooter?: ReactNode
}): ReactElement {
  const { lang } = useI18n()
  return (
    <SharedCropDialog
      labels={imageLabels(t, title)}
      image={toDataUrl(image)}
      onApply={onApply}
      onCancel={onCancel}
      extraFooter={extraFooter}
      lang={lang}
    />
  )
}
