/**
 * Attachment constants for the HWP AI panel; rendering uses `@seuoffice/ui`'s
 * `ComposerAttachments` and `SentAttachments`.
 */

/** clipboard bitmap MIME -> attachment extension (matches ATTACHMENT_IMAGE_EXTS) */
export const PASTE_MIME_EXT: Record<string, string> = {
  'image/png': 'png',
  'image/jpeg': 'jpg',
  'image/gif': 'gif',
  'image/webp': 'webp',
}

/** image attachments sent along with one message */
export const MAX_IMAGES_PER_MESSAGE = 20
