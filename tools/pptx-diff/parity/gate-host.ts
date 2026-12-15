// The stand-ins a parity case hands the frozen TypeScript where the render
// layer takes a callback, and the markers its wire arguments carry in their
// place. crates/pptx-render/tests/parity.rs answers the markers the same way
// (`GateHost`): change both or neither.
import type { FontMetricsProvider, RunStyle } from '../reference/render/metrics'

/** A font provider unlike the heuristic one: every path of a provider is taken. */
export const GATE_METRICS: FontMetricsProvider = {
  metrics(style: RunStyle) {
    const size = style.fontSizePx
    const wide = style.fontFamily.length % 3 === 0
    return {
      ascent: size * 0.75,
      descent: size * 0.25,
      lineHeight: size,
      ...(wide ? { externalLeading: size * 0.125 } : {}),
    }
  },
  measure(text: string, style: RunStyle) {
    const factor = 0.5 + (style.bold ? 0.0625 : 0) + (style.italic ? 0.03125 : 0)
    return text.length * style.fontSizePx * factor
  },
  displayFamily(style: RunStyle) {
    return style.fontFamily.startsWith('X') ? `${style.fontFamily} Display` : (undefined as never)
  },
  substituted(style: RunStyle) {
    return style.fontFamily.startsWith('X')
  },
}

/** GATE_METRICS as the binding sends a provider: four callback slots. */
export const GATE_METRICS_WIRE = {
  metricsOf: { $cb: 'metricsOf' },
  measure: { $cb: 'measure' },
  displayFamily: { $cb: 'displayFamily' },
  substituted: { $cb: 'substituted' },
}

/** A media resolver over `media` (mediaRef to data URL); the case carries the map as `media`. */
export function gateMedia(media: Record<string, string>): (ref: string) => string | undefined {
  return (ref) => (Object.prototype.hasOwnProperty.call(media, ref) ? media[ref] : undefined)
}

/** A media resolver as the binding sends it. */
export const GATE_MEDIA_WIRE = { $cb: 'media' }

/** One call of the frozen TypeScript and the wire form of its arguments. */
export interface ParityCase {
  /** the TypeScript name of the export */
  fn: string
  /** the positional arguments as the binding encodes them (callbacks as markers above) */
  args: unknown[]
  /** the media map behind GATE_MEDIA_WIRE, when the arguments carry it */
  media?: Record<string, string>
  /** the TypeScript call itself, with GATE_METRICS / gateMedia(media) in the markers' places */
  run: () => unknown
}
