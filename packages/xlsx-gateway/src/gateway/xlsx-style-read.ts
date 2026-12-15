import { callGateway } from './gateway-wasm'
import type { FillSpec, StyleColor } from '../domain/style-color'
import { PATTERN_TYPES } from '../domain/style-color'

/// Read-only view of xl/styles.xml for echoing colors back the way they are
/// stored (theme slot + tint, pattern, gradient) — the sidecar only reports
/// the resolved rgb.
export interface StylesheetFormats {
  /// cellXfs index → fill / font list indexes
  xfs: readonly { fillId: number; fontId: number }[]
  /// fills list; null for the `none` pattern or an unreadable fill
  fills: readonly (FillSpec | null)[]
  /// fonts list → explicit font color
  fontColors: readonly (StyleColor | undefined)[]
}

export function parseStylesheetFormats(stylesXml: string): StylesheetFormats {
  const parsed = callGateway<
    Omit<StylesheetFormats, 'fontColors'> & { fontColors: (StyleColor | null)[] }
  >('styles', [stylesXml, PATTERN_TYPES])
  return { ...parsed, fontColors: parsed.fontColors.map((color) => color ?? undefined) }
}
