import type { Slide, SlideDeck } from '@seuoffice/pptx-engine'
import type { RenderSlide } from './render-tree'
import type { MediaResolver } from './fill'
import { layoutArgs, type TextLayoutInput } from './text-layout'
import { HeuristicMetrics, type FontMetricsProvider } from './metrics'
import { renderCall, fusedTrig } from './wasm'

export interface BuildOptions {
  /** Target canvas width (px); height follows the slide aspect ratio. */
  fitWidthPx: number
  /** Font metrics provider (heuristic by default; the frontend injects exact opentype metrics). */
  metrics?: FontMetricsProvider
  /** Image/fill mediaRef → dataUrl. */
  media?: MediaResolver
  /**
   * Current slide number (1-based): slidenum fields display it (model bytes untouched).
   * If omitted, the cached text in <a:fld> is used (which may be stale from before slides were moved).
   */
  slideNo?: number
  /** Line-breaking language for text with no language tag anywhere (unset = no East Asian
   *  rules; see TextLayoutInput.defaultEaLang). */
  defaultEaLang?: DefaultEaLang
}

type DefaultEaLang = TextLayoutInput['defaultEaLang']

export function buildRenderSlide(
  slide: Slide,
  size: SlideDeck['size'],
  opts: BuildOptions,
): RenderSlide {
  const { media, defaultEaLang, slideNo, fitWidthPx } = opts
  const metrics = opts.metrics ?? new HeuristicMetrics()
  return renderCall('buildRenderSlide', [
    {
      elements: slide.elements,
      decorations: slide.decorations,
      bodyPrefix: slide.bodyPrefix,
      path: slide.path,
      bgOwn: slide.bgOwn,
      masterSpHidden: slide.masterSpHidden,
      background: slide.background,
    },
    size,
    layoutArgs({ fusedTrig, metrics, media, defaultEaLang, slideNo, fitWidthPx }),
  ])
}
