import type { TextBody, TextRun } from '@seuoffice/pptx-engine'
import type { RenderTextLayout } from './render-tree'
import { HeuristicMetrics, type FontMetricsProvider } from './metrics'
import type { Viewport } from './coords'
import type { MediaResolver } from './fill'
import { imageHeader } from './image-dpi'
import { renderCall } from './wasm'
export { formatAutoNum } from './auto-num'

type EaLang = Exclude<NonNullable<TextRun['eaLang']>, 'none'>
export const DEFAULT_INSETS_EMU = { l: 91440, t: 45720, r: 91440, b: 45720 }

export interface TextLayoutInput {
  body: TextBody
  boxWidthPx: number
  boxHeightPx: number
  metrics: FontMetricsProvider
  vp: Viewport
  /** Table cells: PowerPoint drops the first paragraph's space-before and the last
      paragraph's space-after (rows stay at their minimum height regardless of them). */
  trimEdgeSpacing?: boolean
  /** Re-run the autofit ladder below a stored fontScale (edit flows only): plain rendering
      honors the cache as-is like PowerPoint on open. */
  refitAutofit?: boolean
  /** Picture bullets (<a:buBlip>) resolve their image through this, like picture fills */
  media?: MediaResolver
  /** Line-breaking language for runs with no language tag anywhere in their inheritance
      chain. Unset = no East Asian rules, which is what PowerPoint for Mac did with such text
      even under a Korean UI; a host that knows better (e.g. an explicit editing-language
      setting) can pass one. */
  defaultEaLang?: EaLang
}

const imageAspectCache = new Map<string, number>()

export const IMAGE_ASPECT_CACHE_MAX = 256

export function imageAspectCacheSize(): number {
  return imageAspectCache.size
}

export function imageAspectCacheKeys(): string[] {
  return [...imageAspectCache.keys()]
}

export function clearImageAspectCache(): void {
  imageAspectCache.clear()
}

/**
 * Width/height ratio of a picture bullet from the image header (PNG/GIF/JPEG); 1 when the
 * format is not recognized. PowerPoint scales the picture to the text height and keeps its
 * aspect, so the reserved advance depends on it.
 */
export function imageAspect(dataUrl: string): number {
  const { key, url } = imageHeader(dataUrl, true)
  const cached = imageAspectCache.get(key)
  if (cached != null) {
    imageAspectCache.delete(key)
    imageAspectCache.set(key, cached)
    return cached
  }
  const ratio = renderCall<number>('imageAspect', [url])
  if (imageAspectCache.size >= IMAGE_ASPECT_CACHE_MAX) {
    const oldest = imageAspectCache.keys().next()
    if (!oldest.done) imageAspectCache.delete(oldest.value)
  }
  imageAspectCache.set(key, ratio)
  return ratio
}

const words =
  typeof Intl.Segmenter === 'function'
    ? new Intl.Segmenter(undefined, { granularity: 'word' })
    : undefined

export function layoutArgs<T extends Pick<TextLayoutInput, 'metrics'>>(input: T) {
  const { metrics } = input
  const native =
    metrics instanceof HeuristicMetrics &&
    metrics.metrics === HeuristicMetrics.prototype.metrics &&
    metrics.measure === HeuristicMetrics.prototype.measure &&
    !metrics.displayFamily &&
    !metrics.substituted
  return {
    ...input,
    metrics: native
      ? undefined
      : {
          metricsOf: metrics.metrics.bind(metrics),
          measure: metrics.measure.bind(metrics),
          displayFamily: metrics.displayFamily?.bind(metrics),
          substituted: metrics.substituted?.bind(metrics),
        },
    segmentWords: words
      ? (text: string) => Array.from(words.segment(text), (s) => s.segment)
      : undefined,
  }
}
export function layoutText(input: TextLayoutInput): RenderTextLayout {
  return renderCall('layoutText', [layoutArgs(input)])
}
