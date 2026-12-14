import {
  buildBlankDocx,
  parseDocx,
  saveDocx,
  type HeaderFooter,
  type NewImage,
  type NoteInfo,
  type SaveBlock,
  type SaveOptions,
  type SectionSettings,
} from '../../../docx-engine/src/index'
import { engineInvoke } from '../../../engine-wasm/src/index'
import { convert } from '../convert'
import type { FurnitureHf } from '../analyze/furniture'
import type { IrPage } from '../ir'
import { systemFontMeasurer } from './fit'
import { applyOutputFontSubstitutions } from './fontmap'

export function bytesToBase64(bytes: Uint8Array): string {
  return convert('docx.base64', bytes)
}

export function nearestHighlight(hex: string): string | undefined {
  return convert<string | null>('docx.highlight', hex) ?? undefined
}

interface FurnitureHfSave {
  header?: HeaderFooter
  footer?: HeaderFooter
  headerFirst?: HeaderFooter
  footerFirst?: HeaderFooter
  titlePg?: boolean
}

interface Plan {
  blocks: SaveBlock[]
  section: SectionSettings
  sectionStartType?: 'nextPage' | 'continuous'
  numbering?: SaveOptions['numbering']
  footnotes?: NoteInfo[]
  hf?: FurnitureHfSave
  pageColor?: string
}

// The column view shares image bytes with the flat page model. Pass only
// compact references to Rust and materialize images selected for output.
function plan(pages: IrPage[], furnitureHf: readonly FurnitureHf[]): Plan {
  const ids = new Map<Uint8Array, number>()
  const media: Uint8Array[] = []
  const model = JSON.stringify(pages, (key, value: unknown) => {
    if (typeof value === 'number' && !Number.isFinite(value))
      return key === 'fontSize' ? 0 : String(value)
    if (value && typeof value === 'object' && 'data' in value && value.data instanceof Uint8Array) {
      const source = ids.get(value.data) ?? media.length
      if (source === media.length) {
        media.push(value.data)
        ids.set(value.data, source)
      }
      return { ...value, data: undefined, source }
    }
    return value
  })
  if (model.length > 64 << 20) throw new Error('PDF Word model exceeds limit')
  const out = engineInvoke('pdfConvert.docx.blocks', [
    model,
    JSON.stringify(furnitureHf),
    { measure: systemFontMeasurer },
  ]) as Plan
  const encoded = new Map<number, string>()
  // The serializer will expand repeated references into separate media parts.
  let remaining = 128 << 20
  const restore = (image: NewImage & { source?: number }) => {
    const id = image.source
    if (id === undefined || !media[id]) throw new Error('Missing PDF Word image')
    remaining -= media[id].byteLength
    if (remaining < 0) throw new Error('PDF Word media exceed limit')
    image.base64 = encoded.get(id) ?? bytesToBase64(media[id])
    encoded.set(id, image.base64)
    delete image.source
  }
  for (const b of out.blocks) {
    if (b.kind === 'image') restore(b.image)
    if (b.kind === 'images') b.images.forEach(restore)
  }
  return out
}
export function pagesToSaveBlocks(
  pages: IrPage[],
  furnitureHf: readonly FurnitureHf[] = [],
): Omit<Plan, 'pageColor'> {
  const { pageColor: _color, ...result } = plan(pages, furnitureHf)
  return result
}

export interface RebuildOptions {
  /** page furniture to re-emit as real docx headers/footers (P17) */
  furnitureHf?: readonly FurnitureHf[]
}

/** IR → brand-new .docx bytes (fully local). */
export async function rebuildDocx(pages: IrPage[], opts: RebuildOptions = {}): Promise<Uint8Array> {
  const scans = pages.filter((page) => (page.scanned || page.degraded) && page.render)
  if (scans.length) {
    const sizes = convert<Array<[number, number]>>(
      'docx.scanSizes',
      scans.map((p) => [p.widthPt, p.heightPt]),
    )
    for (const [i, page] of scans.entries()) {
      const [width, height] = sizes[i]!
      page.widthPt = width
      page.heightPt = height
    }
  }
  // uninstalled families → metric-compatible stand-ins (P21 A); the assembly
  // loop then preflights every line against its output column's real width
  applyOutputFontSubstitutions(pages, opts.furnitureHf ?? [])
  const { blocks, section, sectionStartType, numbering, footnotes, hf, pageColor } = plan(
    pages,
    opts.furnitureHf ?? [],
  )
  const parsed = await parseDocx(await buildBlankDocx())
  return saveDocx(parsed, blocks, {
    section,
    ...(sectionStartType !== undefined ? { sectionStartType } : {}),
    ...(numbering !== undefined ? { numbering } : {}),
    ...(footnotes !== undefined ? { footnotes } : {}),
    ...(pageColor !== undefined ? { pageColor } : {}),
    ...(hf?.header !== undefined ? { header: hf.header } : {}),
    ...(hf?.footer !== undefined ? { footer: hf.footer } : {}),
    ...(hf?.headerFirst !== undefined ? { headerFirst: hf.headerFirst } : {}),
    ...(hf?.footerFirst !== undefined ? { footerFirst: hf.footerFirst } : {}),
    ...(hf?.titlePg === true ? { titlePg: true } : {}),
    ...(hf !== undefined ? { hfAllSections: true } : {}),
  })
}
