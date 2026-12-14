/**
 * The Markdown editor's app-owned asset list, `assets/.seuoffice-assets.json`
 * next to the document, or the list an earlier version wrote there under its
 * old name (`OLD_ASSET_MANIFEST_FILENAMES`), which stays in use. Same format
 * and rules as apps/markdown/src/main/asset-lifecycle.ts: files the app wrote
 * (name + SHA-256), and per document the names its saved text references.
 * Files not listed there are the user's and are never touched.
 *
 * A converted .md file is a finished save, so its pictures go under
 * `documents[<file name>]` (not `pending`, which the editor deletes when an
 * unsaved session is discarded).
 */
import { structure } from '../structure'
import { OLD_ASSET_MANIFEST_FILENAMES } from '../old-names'

/** the list's name in an assets folder that has none yet */
export const ASSET_MANIFEST_FILENAME = '.seuoffice-assets.json'

export interface OwnedAssetRecord {
  name: string
  sha256: string
}

export interface OwnedAssetManifest {
  version: 1
  files: OwnedAssetRecord[]
  /** Markdown file name -> app-owned files referenced by its last successful save */
  documents: Record<string, string[]>
  /** newly created files stay protected until their owning document saves */
  pending: Record<string, string[]>
}

const reserved = [ASSET_MANIFEST_FILENAME, ...OLD_ASSET_MANIFEST_FILENAMES]

export function parseAssetManifest(text: string | null | undefined): OwnedAssetManifest {
  const value = structure<OwnedAssetManifest>('export.manifest', { text, reserved })
  Object.setPrototypeOf(value.documents, null)
  Object.setPrototypeOf(value.pending, null)
  return value
}
/**
 * Merge a converted document's pictures into the manifest text found on
 * disk (null when there is none) and return the text to write back. Other
 * files, other documents and every pending list are kept as they are; this
 * document's reference list becomes exactly `records`, as after a save.
 * Throws when the existing manifest is unreadable or already owns one of
 * the names with different content: the caller must not overwrite it then.
 */
export function mergeAssetManifest(
  existing: string | null | undefined,
  documentName: string,
  records: readonly OwnedAssetRecord[],
): string {
  const manifest = structure<OwnedAssetManifest>('export.manifest', {
    text: existing,
    documentName,
    records,
    reserved,
  })
  // Match the editor's host locale and JSON property enumeration.
  manifest.files.sort((a, b) => a.name.localeCompare(b.name))
  return JSON.stringify(manifest, null, 2) + '\n'
}
