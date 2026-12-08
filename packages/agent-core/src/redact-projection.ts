/**
 * Bidirectional string-offset projection for source-text editors (HTML, XML,
 * plain-text views) that replace withheld spans with `{{label}}` markers before
 * showing text to a model. Pure, total, zero dependencies.
 */
import { placeholderSource, type SanitizeLabelOptions } from './redact-core'

export interface TextWithheldSpan {
  readonly start: number
  readonly end: number
  readonly label: string
}

export interface TextRedactionProjection {
  /** Model-facing string with every withheld span replaced by its `{{label}}` placeholder. */
  readonly viewText: string
  /** Deduplicated sorted spans in the raw document. */
  readonly spans: readonly TextWithheldSpan[]
  /** Distinct sanitized placeholder labels present in the projection. */
  readonly labels: readonly string[]
  /** Translate a raw document offset into the projected model-facing offset. */
  toViewOffset(rawOffset: number): number
  /** Translate a projected model-facing offset back into the raw document offset. */
  toRawOffset(viewOffset: number): number
  /** Project a `[rawStart, rawEnd]` slice into `[viewStart, viewEnd]`. */
  projectRange(rawStart: number, rawEnd: number): { start: number; end: number }
}

interface ProjectionSegment {
  readonly rawStart: number
  readonly rawEnd: number
  readonly viewStart: number
  readonly viewEnd: number
}

/**
 * Sort spans ascending by start and drop any span that overlaps or sits inside
 * an already accepted earlier span.
 */
export function dedupeWithheldSpans(
  spans: readonly TextWithheldSpan[],
  textLength?: number,
): TextWithheldSpan[] {
  const clamped: TextWithheldSpan[] = []
  for (const span of spans) {
    const start = Math.max(0, Math.floor(span.start))
    const rawEnd = Math.max(start, Math.floor(span.end))
    const end = textLength !== undefined ? Math.min(rawEnd, textLength) : rawEnd
    if (end <= start) continue
    clamped.push({ start, end, label: span.label })
  }
  clamped.sort((a, b) => a.start - b.start || b.end - a.end)
  const out: TextWithheldSpan[] = []
  let cursor = 0
  for (const span of clamped) {
    if (span.start < cursor) continue
    out.push(span)
    cursor = span.end
  }
  return out
}

/**
 * Project raw source text into model-facing text with bidirectional offset
 * mapping (`toViewOffset` / `toRawOffset` / `projectRange`).
 */
export function createTextRedactionProjection(
  rawText: string,
  rawSpans: readonly TextWithheldSpan[],
  options?: SanitizeLabelOptions,
): TextRedactionProjection {
  const spans = dedupeWithheldSpans(rawSpans, rawText.length)
  if (spans.length === 0) {
    return {
      viewText: rawText,
      spans: [],
      labels: [],
      toViewOffset: (rawOffset) => Math.max(0, Math.min(rawOffset, rawText.length)),
      toRawOffset: (viewOffset) => Math.max(0, Math.min(viewOffset, rawText.length)),
      projectRange: (rawStart, rawEnd) => ({
        start: Math.max(0, Math.min(rawStart, rawText.length)),
        end: Math.max(0, Math.min(rawEnd, rawText.length)),
      }),
    }
  }

  const segments: ProjectionSegment[] = []
  const labelSet = new Set<string>()
  let viewText = ''
  let rawCursor = 0

  for (const span of spans) {
    viewText += rawText.slice(rawCursor, span.start)
    const viewStart = viewText.length
    const marker = placeholderSource(span.label, options)
    labelSet.add(span.label)
    viewText += marker
    const viewEnd = viewText.length
    segments.push({
      rawStart: span.start,
      rawEnd: span.end,
      viewStart,
      viewEnd,
    })
    rawCursor = span.end
  }
  viewText += rawText.slice(rawCursor)

  const toViewOffset = (rawOffset: number): number => {
    const clamped = Math.max(0, Math.min(rawOffset, rawText.length))
    let delta = 0
    for (const seg of segments) {
      if (clamped < seg.rawStart) return clamped + delta
      if (clamped <= seg.rawEnd) return seg.viewStart
      delta += seg.viewEnd - seg.viewStart - (seg.rawEnd - seg.rawStart)
    }
    return clamped + delta
  }

  const toRawOffset = (viewOffset: number): number => {
    const clamped = Math.max(0, Math.min(viewOffset, viewText.length))
    let delta = 0
    for (const seg of segments) {
      if (clamped < seg.viewStart) return clamped + delta
      if (clamped <= seg.viewEnd) return seg.rawStart
      delta += seg.rawEnd - seg.rawStart - (seg.viewEnd - seg.viewStart)
    }
    return clamped + delta
  }

  const projectRange = (rawStart: number, rawEnd: number): { start: number; end: number } => {
    const s = Math.max(0, Math.min(rawStart, rawText.length))
    const e = Math.max(s, Math.min(rawEnd, rawText.length))
    let viewStart = toViewOffset(s)
    let viewEnd = toViewOffset(e)
    for (const seg of segments) {
      if (seg.rawStart < e && seg.rawEnd > s) {
        if (seg.viewStart < viewStart) viewStart = seg.viewStart
        if (seg.viewEnd > viewEnd) viewEnd = seg.viewEnd
      }
    }
    return { start: viewStart, end: viewEnd }
  }

  return {
    viewText,
    spans,
    labels: [...labelSet],
    toViewOffset,
    toRawOffset,
    projectRange,
  }
}
