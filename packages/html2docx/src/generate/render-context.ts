import { html } from './binding'

export function createRenderContext(settings: object = {}, options: object = {}) {
  const layout = html<{
    pageWidthDxa: number
    pageHeightDxa: number
    pageMargins: Record<string, number>
    measurementScale: number
    contentDxa: number
  }>('context', { settings, options })
  return {
    ...layout,
    settings,
    options,
    pxToTwips: (px: number) =>
      Number.isFinite(px) ? Math.round(px * 15 * layout.measurementScale) : 0,
  }
}
