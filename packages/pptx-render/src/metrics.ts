import { renderCall } from './wasm'
/**
 * 2.3 Text metrics (fidelity linchpin) — font metrics abstraction layer.
 *
 * The key to fidelity is owning the font metrics: don't rely on browser Canvas
 * measureText (untestable, inconsistent across environments); instead parse real
 * font files with opentype.js to get exact advance width / ascent / descent, so
 * any environment (including node unit tests) yields deterministic wrapping and
 * line-height results.
 *
 * Design: FontMetricsProvider interface + two implementations:
 *   1. OpentypeMetrics — real fonts (opentype.Font), pixel-accurate.
 *   2. HeuristicMetrics — deterministic fallback without font files (advance
 *      estimated by character class), keeping wrapping logic unit-testable and
 *      cross-environment consistent; once the frontend loads real fonts it
 *      switches to exact metrics automatically.
 */

export interface RunStyle {
  fontFamily: string
  fontSizePx: number
  bold: boolean
  italic: boolean
  /** Apply kern pairs when measuring (PowerPoint kerns only at fontSize ≥ rPr kern; default true) */
  kerning?: boolean
  /** CJK substitution script for a missing fontFamily (from run altLang/lang or the
   *  bucket @charset, PowerPoint semantics); overrides name-based classification */
  substScript?: 'ja' | 'ko' | 'sc' | 'tc'
  /** The text has no CJK characters: a missing family substitutes as western even when
   *  its name looks CJK (PowerPoint picks the substitute per character script — prod_026's
   *  "ISO 45001" in a missing NanumSquare face sets in Calibri, not Malgun) */
  latinOnly?: boolean
  /**
   * Withheld from the model: the label is all a model ever sees in place of the
   * run's words. Carried on the style so every token a run splits into inherits
   * it — a run is broken into words and glyphs for layout, and the tokens are
   * the only thing the render tree keeps afterwards.
   */
  redact?: string
}

export interface FontMetrics {
  /** Ascent at the font size (baseline to top, px) */
  ascent: number
  /** Descent at the font size (baseline to bottom, px, positive) */
  descent: number
  /** Suggested line height (px) — the line box, without external leading */
  lineHeight: number
  /** External leading (hhea lineGap, px): advances the next line but sits outside the
   *  line box (CoreText/PowerPoint single-spacing = lineHeight + externalLeading) */
  externalLeading?: number
}

export interface FontMetricsProvider {
  /** Line metrics for this font + size. */
  metrics(style: RunStyle): FontMetrics
  /** Advance width of a piece of text under this style (px). */
  measure(text: string, style: RunStyle): number
  /**
   * CSS font family actually used for drawing. When a missing font is substituted
   * by an installed one, return the substitute name so the renderer draws with the
   * same font file the metrics used (otherwise baked run x positions drift from the
   * real widths of the browser's own fallback font → overlap/squeezing).
   * Unimplemented = use the original name. `text` lets implementations adjust per
   * script (complex-script runs measure/draw with the same shaping font).
   */
  displayFamily?(style: RunStyle, text?: string): string
  /**
   * True when the requested family is missing and a same-script/class font was
   * substituted. PowerPoint never kerns substituted text, so layout drops kerning for
   * these runs. Metric-compatible alias resolutions (Calibri→Carlito) are NOT
   * substitutions — PowerPoint has those fonts and kerns them. Unimplemented = never.
   */
  substituted?(style: RunStyle): boolean
}

export function graphemes(text: string): string[] {
  return renderCall('graphemes', [text])
}

export function isWideChar(code: number): boolean {
  return renderCall('isWideChar', [code])
}

export class HeuristicMetrics implements FontMetricsProvider {
  metrics(style: RunStyle): FontMetrics {
    return renderCall('heuristicMetrics', [style])
  }
  measure(text: string, style: RunStyle): number {
    return renderCall('heuristicMeasure', [text, style])
  }
}

// ── Exact metrics via opentype.js ───────────────────────────────────

/** Minimal interface of opentype.Font (avoids a hard type dependency; the frontend injects the real instance). */
export interface OpentypeFontLike {
  unitsPerEm: number
  ascender: number
  descender: number
  /** hhea lineGap (external leading, font units); part of the single-spacing line height */
  lineGap?: number
  /** options matches opentype.js Font.getAdvanceWidth (kerning defaults to true) */
  getAdvanceWidth(text: string, fontSize: number, options?: { kerning?: boolean }): number
  /** Optional: char → glyph index (0 = missing glyph). Used for the missing-glyph heuristic fallback. */
  charToGlyphIndex?(char: string): number
}

/**
 * Exact metrics using fonts already loaded via opentype.js.
 * fontResolver: returns the font instance for family+bold+italic (undefined if not found → caller falls back).
 */
export class OpentypeMetrics implements FontMetricsProvider {
  constructor(
    private fontResolver: (style: RunStyle) => OpentypeFontLike | undefined,
    private fallback: FontMetricsProvider = new HeuristicMetrics(),
  ) {}

  metrics(style: RunStyle): FontMetrics {
    const font = this.fontResolver(style)
    if (!font) return this.fallback.metrics(style)
    const scale = style.fontSizePx / font.unitsPerEm
    const ascent = font.ascender * scale
    const descent = Math.abs(font.descender) * scale
    // Single spacing includes the hhea lineGap as EXTERNAL leading: CoreText — and with
    // it PowerPoint for Mac — paces Times New Roman/Arial at (asc+desc+gap) = 1.15em,
    // not the bare asc+desc 1.107/1.117em (dropping the gap made multi-line text creep
    // upward). The gap advances lines but stays outside the line box.
    const lineGap = (font.lineGap ?? 0) * scale
    return {
      ascent,
      descent,
      lineHeight: ascent + descent,
      ...(lineGap > 0 ? { externalLeading: lineGap } : {}),
    }
  }

  measure(text: string, style: RunStyle): number {
    const font = this.fontResolver(style)
    if (!font) return this.fallback.measure(text, style)
    try {
      // Missing-glyph guard: if any character has no glyph (e.g. CJK landing on a Latin
      // font) → fall back to heuristics for the whole run, so advance=0 doesn't make
      // line widths badly undersized.
      if (font.charToGlyphIndex) {
        for (const ch of text) {
          if (font.charToGlyphIndex(ch) === 0) return this.fallback.measure(text, style)
        }
      }
      return font.getAdvanceWidth(text, style.fontSizePx, { kerning: style.kerning !== false })
    } catch {
      return this.fallback.measure(text, style)
    }
  }
}
