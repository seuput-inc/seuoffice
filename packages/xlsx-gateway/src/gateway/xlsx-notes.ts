import { type SheetThread } from './xlsx-threaded-comments'

export type { SheetThread, SheetThreadReply } from './xlsx-threaded-comments'

export class NoteEditError extends Error {}

/**
 * A picture painted onto a note.
 *
 * Excel shows a picture in a note by painting it onto the note's shape as a
 * picture fill, so the bytes live in `xl/media` and the note's shape reaches
 * them through the VML part's own relationships.
 */
export interface NotePicture {
  readonly mediaType: 'image/png' | 'image/jpeg' | 'image/gif'
  readonly base64: string
  /**
   * The picture's pixel size. The shape is given the picture's own
   * proportions: a fill is stretched to the shape's frame, so a shape the size
   * of the text box would squash the photograph into it.
   */
  readonly widthPx: number
  readonly heightPx: number
  /// The file name, carried into the picture's title.
  readonly name?: string | undefined
}

export interface SheetNote {
  readonly row: number
  readonly column: number
  readonly author: string
  readonly text: string
  /// Threaded comment metadata (text is the root text); `null` turns a
  /// threaded cell back into a plain note.
  readonly thread?: SheetThread | null | undefined
  /**
   * The picture this note shows.
   *
   * `undefined` says nothing about the picture: whatever the note was already
   * carrying is kept. `null` takes the picture away.
   */
  readonly picture?: NotePicture | null | undefined
}
