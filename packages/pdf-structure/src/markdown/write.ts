/**
 * Document tree → Markdown (spec §3). Pure: returns the text, the pictures
 * to write under `assets/`, the manifest entries that make them app-owned,
 * and warnings. Takes source, translated and bilingual trees alike: a
 * bilingual tree already lists each translated block after its original.
 */
import { structure, structureHash } from '../structure'
import type { DocumentTree } from '../tree/types'
import type { OwnedAssetRecord } from './manifest'
/** folder next to the .md file that holds its pictures (the editor's convention) */
export const ASSETS_DIR = 'assets'

export interface MarkdownAsset {
  /** file name inside `assets/`: `<sha256>.<png|jpg>` */
  name: string
  /** path the Markdown references, relative to the .md file */
  path: string
  sha256: string
  mime: 'image/png' | 'image/jpeg'
  data: Uint8Array
}

/**
 * Conversion notes for the result report. `message` is English for logs and
 * the terminal; screens localize from `kind` and the fields.
 */
export type MarkdownWarning =
  | { kind: 'pageAsImage'; page: number; reason: 'scanned' | 'degraded'; message: string }
  | { kind: 'allPagesAsImages'; message: string }
  | { kind: 'figureWithoutImage'; page: number; message: string }
  | { kind: 'formulaAsCode'; page: number; message: string }
  | { kind: 'footnoteMissing'; page: number; footnoteId: string; message: string }
  | { kind: 'footnoteUnreferenced'; page: number; footnoteId: string; message: string }
  | { kind: 'footnoteLinkFailed'; page: number; message: string }

export type MarkdownWarningKind = MarkdownWarning['kind']

export interface MarkdownConversion {
  markdown: string
  /** distinct pictures, in first-use order */
  assets: MarkdownAsset[]
  /** entries to register in `assets/.seuoffice-assets.json` (see mergeAssetManifest) */
  manifestEntries: OwnedAssetRecord[]
  warnings: MarkdownWarning[]
}

export function treeToMarkdown(tree: DocumentTree): MarkdownConversion {
  const buffers: Uint8Array[] = []
  const blocks = tree.blocks.map((b) => {
    if (b.kind !== 'image' && b.kind !== 'pageImage') return b
    const data = buffers.push(b.data) - 1
    return { ...b, data, sha256: structureHash(b.data), empty: b.data.length === 0 }
  })
  const result = structure<
    Omit<MarkdownConversion, 'assets'> & {
      assets: (Omit<MarkdownAsset, 'data'> & { data: number })[]
    }
  >('export.markdown', { ...tree, blocks })
  const assets = result.assets.map((asset) => {
    const data = buffers[asset.data]
    if (!data) throw new Error('missing Markdown image')
    return { ...asset, data }
  })
  return { ...result, assets }
}
