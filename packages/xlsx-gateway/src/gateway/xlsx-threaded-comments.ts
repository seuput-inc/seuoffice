import { callGateway } from './gateway-wasm'
/// Keeps `xl/threadedComments/*.xml` in step with a note rewrite. Excel
/// stores a modern comment twice: the thread part holds the real text and
/// the legacy comments part only mirrors it behind a "[Threaded comment]"
/// notice. Rewriting the mirror alone leaves Excel showing the stale thread.

export interface LegacyCommentEntry {
  readonly author: string
  readonly text: string
}

export interface SheetThreadReply {
  readonly id: string
  readonly personId: string
  readonly author: string
  readonly dT: string
  readonly text: string
}

/// A threaded (modern) comment: the root's identity plus its replies. The
/// root text travels in the note's `text`.
export interface SheetThread {
  readonly id: string
  readonly personId: string
  readonly author: string
  readonly dT: string
  readonly done: boolean
  readonly replies: readonly SheetThreadReply[]
}

/// Stable person GUID derived from the display name, so the same user maps
/// to one `<person>` across sessions without storing anything (FNV-1a over
/// four seeds, laid out as a braced GUID like Excel's).
export function personIdFor(displayName: string): string {
  return callGateway('personId', [displayName])
}

/// Legacy `<comment>` entries keyed by cell reference, so the untouched
/// mirror of a thread (author `tc={id}`, notice text) survives the rewrite.
export function parseLegacyComments(commentsXml: string): Map<string, LegacyCommentEntry> {
  return new Map(
    Object.entries(
      callGateway('legacyComments', [commentsXml]) as Record<string, LegacyCommentEntry>,
    ),
  )
}
