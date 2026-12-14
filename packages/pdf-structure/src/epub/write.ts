/**
 * Document tree → EPUB 3 bytes (spec §5, §4 cover and book info). Takes the
 * original, translated and bilingual trees alike.
 *
 * Layout:
 *   mimetype                 first entry, stored (not compressed), no extra field
 *   META-INF/container.xml
 *   OEBPS/content.opf        package document
 *   OEBPS/nav.xhtml          heading tree (toc) + original page numbers (page-list)
 *   OEBPS/style.css
 *   OEBPS/cover.xhtml        when the cover is on and an image was given
 *   OEBPS/chapter-NNN.xhtml  one per level-1 heading (chapter split), or
 *                            one per original page with `pageBreaks`
 *   OEBPS/images/…           content-hash names; identical images stored once
 */
import JSZip from 'jszip'
import { structure, structureHash } from '../structure'
import type { DocumentTree, InlineRun, CaptionBlock, TreeBlock } from '../tree/types'
import { languageTag } from './xml'
import { latexToMathMl } from './math'
import type { EpubLanguageOptions } from './language'

export interface EpubWriteOptions extends EpubLanguageOptions {
  /** dc:title. Callers prefill it from the tree's document info, else the file name. */
  title: string
  /** dc:creator; left out when empty */
  author?: string
  /** cover page from `coverPng` (default on) */
  cover?: boolean
  /** the first page rendered as PNG; the cover image */
  coverPng?: Uint8Array
  /** dc:identifier; defaults to a urn:uuid derived from the title and page fingerprints */
  identifier?: string
  /** dcterms:modified and zip entry times; defaults to now */
  modified?: Date
  /** alt text of a page kept as a picture; defaults to `Page N` */
  pageImageAlt?: (page: number) => string
  /**
   * one XHTML file per original page, so every reading system starts each
   * page on a new screen (default: chapters only, text flows across pages)
   */
  pageBreaks?: boolean
}

// Resolve external host services before rendering. Image bytes stay outside
// the JSON document and the serializer only returns their buffer indices.
function runs(input: InlineRun[]) {
  return input.map((r) => {
    if (r.kind === 'math') return { ...r, mathml: latexToMathMl(r.latex, false) }
    if (r.kind === 'text' && r.href) {
      try {
        return {
          ...r,
          external: new URL(r.href).href.replace(/[\s"<>`{}|\\^]/g, (c) => encodeURIComponent(c)),
        }
      } catch {
        return { ...r, external: undefined }
      }
    }
    return r
  })
}
function caption(b?: CaptionBlock) {
  return b && { ...b, lang: languageTag(b.lang), runs: runs(b.runs) }
}

interface Entry {
  path: string
  data: string | number
  store?: boolean
}

export async function writeEpub(
  tree: DocumentTree,
  options: EpubWriteOptions,
): Promise<Uint8Array> {
  const modified = options.modified ?? new Date()
  const buffers: Uint8Array[] = []
  const cover = options.coverPng
  const bind = (b: TreeBlock) => {
    const lang = languageTag(b.lang)
    switch (b.kind) {
      case 'math':
        return { ...b, lang, mathml: latexToMathMl(b.latex, true) }
      case 'image':
      case 'pageImage': {
        const data = buffers.push(b.data) - 1
        const host =
          b.kind === 'image'
            ? { caption: caption(b.caption), captionTranslation: caption(b.captionTranslation) }
            : { alt: options.pageImageAlt?.(b.page) }
        return {
          ...b,
          lang,
          ...host,
          data,
          sha256: structureHash(b.data),
          empty: b.data.length === 0,
        }
      }
      case 'table':
        return {
          ...b,
          lang,
          caption: caption(b.caption),
          table: {
            ...b.table,
            cells: b.table.cells.map((c) => ({ ...c, paragraphs: c.paragraphs.map(runs) })),
          },
        }
      case 'pageBreak':
        return b
      default:
        return { ...b, lang, runs: runs(b.runs) }
    }
  }
  const entries = structure<Entry[]>('export.epub', {
    tree: {
      ...tree,
      targetLanguage: languageTag(tree.targetLanguage),
      rawTargetLanguage: tree.targetLanguage,
      blocks: tree.blocks.map(bind),
      footnotes: tree.footnotes.map((f) => ({ ...f, blocks: f.blocks.map(bind) })),
    },
    title: options.title,
    author: options.author,
    identifier: options.identifier,
    language: languageTag(options.language),
    uiLanguage: languageTag(options.uiLanguage),
    pageBreaks: options.pageBreaks,
    modified: modified.toISOString().replace(/\.\d{3}Z$/, 'Z'),
    cover:
      options.cover !== false && cover?.length
        ? { data: buffers.push(cover) - 1, header: Array.from(cover.subarray(0, 2)) }
        : undefined,
  })
  // Preserve the on-disk DEFLATE stream, timestamps and local header format.
  const zip = new JSZip()
  for (const entry of entries) {
    const data = typeof entry.data === 'number' ? buffers[entry.data] : entry.data
    if (data === undefined) throw new Error('missing EPUB image')
    zip.file(entry.path, data, {
      date: modified,
      createFolders: false,
      ...(entry.store ? { compression: 'STORE' as const } : {}),
    })
  }
  return zip.generateAsync({
    type: 'uint8array',
    compression: 'DEFLATE',
    compressionOptions: { level: 6 },
  })
}
