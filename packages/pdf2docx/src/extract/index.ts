/**
 * Extraction layer — the ONLY layer that talks to PDFium. Produces plain data
 * (chars, images, page geometry, quality flags) for the pure-geometry analysis
 * layer. No filesystem access; the initialized wasm module comes from the caller.
 */
import { convert } from '../convert'
import { detectVectorRegions } from '../analyze/vector'

import type { Rect } from '../geometry'
import { bboxOfPoints, intersectArea, overlapRatio, rectArea } from '../geometry'
import type { PdfChar, PageRender, RawPath, RawSubpath } from '../ir'
import { pageAnchorName } from '../ir'
import { scriptOf } from '../script'
import type { PdfiumModule } from './pdfium'
import {
  allocate,
  BITMAP_FORMAT_BGR,
  BITMAP_FORMAT_BGRA,
  BITMAP_FORMAT_BGRX,
  BITMAP_FORMAT_GRAY,
  FPDF_ANNOT_WIDGET,
  FPDF_FORMFIELD_CHECKBOX,
  FPDF_FORMFIELD_RADIOBUTTON,
  FPDF_FORMFIELD_TEXT,
  FPDF_FORMFLAG_TEXT_MULTILINE,
  FPDF_FORMFLAG_TEXT_PASSWORD,
  FPDF_PAGEOBJ_FORM,
  FPDF_PAGEOBJ_IMAGE,
  FPDF_PAGEOBJ_PATH,
  FPDF_PAGEOBJ_SHADING,
  FPDF_PAGEOBJ_TEXT,
  PDFACTION_GOTO,
  PDFACTION_URI,
  withAlloc,
} from './pdfium'
import { familyFromPsName, italicFromPsName, SUBSET_PREFIX, weightFromPsName } from './fontname'
import type { PsNameWeight } from './fontname'
import { encodeRgbaPng } from './png'

export { withPdfDocument, withPdfDocumentAsync, withAlloc, PdfLoadError } from './pdfium'
export type { PdfiumModule, PdfLoadErrorCode } from './pdfium'
export { encodeRgbaPng } from './png'
export { familyFromPsName } from './fontname'

export interface ExtractedImage {
  /** placement box on the page (PDF points) */
  box: Rect
  data: Uint8Array
  mime: 'image/png' | 'image/jpeg'
  pixelWidth: number
  pixelHeight: number
  /** source paint order (top-level page-object index, P16 A) */
  z?: number
  /** rasterized pattern fill (P35), not a picture the author placed */
  synthetic?: true
}

export interface ExtractedPage {
  index: number
  widthPt: number
  heightPt: number
  rotation: number
  chars: PdfChar[]
  images: ExtractedImage[]
  /** raw page path objects (table-line / shading raw material) */
  paths: RawPath[]
  degraded: boolean
  degradedReason?: string
  scanned: boolean
  hasStructTree: boolean
  render?: PageRender
  /** vector-illustration regions rasterized into `images` (their chars/paths are dropped) */
  vectorRegions: Rect[]
  /** searchable scan: the invisible OCR layer was flipped visible and the scan bitmap dropped (P27) */
  ocrTextRecovered?: boolean
  /** graphics-dominant searchable scan: exported as its full-page render (P29 B) */
  ocrImageKept?: boolean
  /** extraction lost ALL visible body text with nothing carrying it (P27 guard input) */
  textLost?: boolean
  /** cell-data mode: rotated chars dropped instead of a vertical-text degrade */
  rotatedDropped?: number
  /** extracted in cell-data mode (xlsx) — analysis may relax table gates */
  cellData?: boolean
  /** share of bad (U+FFFD / private-use) code points among text chars (P4 confidence input) */
  badUnicodeRatio: number
  /**
   * page-covering background stack (gradient shading / raster wallpaper)
   * rendered to a bitmap (P9 B) — the rebuild layer pins it behind the text
   * as a full-page behindDoc float. Absent on plain (white / flat-fill) pages.
   */
  bgRender?: PageRender
  /**
   * print content box (P35): all ink sits inside uniform page margins
   * (browser/driver prints). Background rules measure page-covering fills
   * against it — a body wash never reaches the paper edge on such pages.
   */
  contentBox?: Rect
  /**
   * non-page-covering gradient shadings rasterized transparent (P19): slide
   * title bars / accent strips. Consumed ONLY by the canvas rebuild path —
   * flow pages drop them exactly as before.
   */
  decorImages?: ExtractedImage[]
}

export interface ExtractOptions {
  /** raster scale for full-page fallback renders (pixels per PDF point), default 2 */
  renderScale?: number
  /**
   * rasterize vector-illustration regions and drop the text they cover
   * (default true). The xlsx exporter turns this off: it cannot carry images,
   * so swallowed text (CAD title blocks, chart labels, bordered tables
   * misdetected as art) would be lost outright — kept text flows through the
   * normal block/table analysis instead.
   */
  rasterizeVectorRegions?: boolean
  /**
   * cell-data mode (xlsx): a vertical-text page ships its horizontal chars
   * (rotated map/floor-plan labels dropped — they cannot become cells) rather
   * than degrading wholesale; a fully rotated page still falls through to the
   * content-lost guard.
   */
  cellData?: boolean
  /**
   * skip the eager scale-2 fallback render on scanned pages when the caller
   * will run OCR first and render the scale-2 fallback lazily only if OCR declines.
   */
  deferScannedRender?: boolean
}

export function looksLikeMojibake(codes: readonly number[]): boolean {
  return convert('extract.mojibake', codes)
}
const SCANNED_IMAGE_COVER = 0.8
// Glyph and path arrays are sent as UTF-8 blobs to avoid building a second object tree.
function readModel<T>(name: string, ...args: unknown[]): T {
  const bytes = convert<Uint8Array>('extract.' + name, ...args)
  return JSON.parse(new TextDecoder().decode(bytes)) as T
}

const utf8Decoder = new TextDecoder()

function toHexColor(r: number, g: number, b: number): string {
  const hex = (v: number) => v.toString(16).padStart(2, '0').toUpperCase()
  return hex(r) + hex(g) + hex(b)
}

const isWhitespaceCode = (code: number): boolean =>
  code === 0x20 || code === 0xa0 || code === 0x0d || code === 0x0a || code === 0x09

interface FontInfo {
  family: string
  italic: boolean
  /** explicit weight declared by the PS name's style tokens (the family name
   * no longer carries them); overrides the descriptor's StemV-derived weight */
  nameWeight: PsNameWeight
}

/** PDF FontDescriptor flags bit 7 (value 64) = italic */
const FONT_FLAG_ITALIC = 1 << 6

/** the embedded font's real family name (FPDFFont_GetFamilyName), '' when absent */
function readFontFamilyName(m: PdfiumModule, textPage: number, index: number): string {
  const obj = m._FPDFText_GetTextObject(textPage, index)
  if (!obj) return ''
  const font = m._FPDFTextObj_GetFont(obj)
  if (!font) return ''
  const needed = m._FPDFFont_GetFamilyName(font, 0, 0)
  if (needed <= 1 || needed > 65536) return ''
  return withAlloc(m, needed, (buf) => {
    m._FPDFFont_GetFamilyName(font, buf, needed)
    return utf8Decoder
      .decode(m.HEAPU8.subarray(buf, buf + needed - 1))
      .replace(SUBSET_PREFIX, '')
      .trim()
  })
}

function readCharFontInfo(m: PdfiumModule, textPage: number, index: number): FontInfo | null {
  return withAlloc(m, 4, (flagsPtr) => {
    const needed = m._FPDFText_GetFontInfo(textPage, index, 0, 0, flagsPtr)
    if (needed <= 0 || needed > 65536) return null
    return withAlloc(m, needed, (buf) => {
      m._FPDFText_GetFontInfo(textPage, index, buf, needed, flagsPtr)
      // buffer is UTF-8 with a trailing NUL; usually the PostScript name
      const psName = utf8Decoder
        .decode(m.HEAPU8.subarray(buf, buf + needed - 1))
        .replace(SUBSET_PREFIX, '')
      const flags = m.HEAPU32[flagsPtr >> 2]! | 0
      const italic =
        (flags & FONT_FLAG_ITALIC) !== 0 ||
        /italic|oblique/i.test(psName) ||
        italicFromPsName(psName)
      const nameWeight = weightFromPsName(psName)
      // rFonts needs the FAMILY name — a PS name makes Word substitute fonts.
      // Subset fonts often carry the PS name even in their name table, so the
      // heuristic runs over GetFamilyName's answer too (space-containing real
      // family names pass through untouched).
      const family = familyFromPsName(readFontFamilyName(m, textPage, index) || psName)
      return { family, italic, nameWeight }
    })
  })
}

// ── invisible-glyph verification (P20) ──
// Word's hidden formatting marks (section/page-break labels) can arrive as Type 3 glyphs
// with broken bounding boxes: the text layer extracts them but no renderer
// paints a single pixel. Chars with an EMPTY font family are the suspects;
// a tiny region render confirms — no dark ink where a dark glyph should be
// means the char is invisible in the source and rides to the docx as
// w:vanish. Direction is conservative: any ink found keeps the char visible.

const INKLESS_RENDER_SCALE = 3

function markInklessChars(m: PdfiumModule, page: number, chars: PdfChar[]): void {
  const probes = convert<Array<[Rect, number[]]>>('extract.probes', chars)
  for (const [region, indices] of probes) {
    if (regionHasDarkInk(m, page, region)) continue
    for (const i of indices) chars[i]!.invisible = true
  }
}

/** render the region and report whether any pixel reads as dark ink */
function regionHasDarkInk(m: PdfiumModule, page: number, region: Rect): boolean {
  const pageWidthPt = m._FPDF_GetPageWidthF(page)
  const pageHeightPt = m._FPDF_GetPageHeightF(page)
  const width = Math.max(1, Math.round((region.x1 - region.x0) * INKLESS_RENDER_SCALE))
  const height = Math.max(1, Math.round((region.y1 - region.y0) * INKLESS_RENDER_SCALE))
  const bitmap = boundedBitmap(m, width, height, 0)
  if (!bitmap) return true // cannot verify → keep visible
  try {
    m._FPDFBitmap_FillRect(bitmap, 0, 0, width, height, 0xffffffff)
    m._FPDF_RenderPageBitmap(
      bitmap,
      page,
      Math.round(-region.x0 * INKLESS_RENDER_SCALE),
      Math.round(-(pageHeightPt - region.y1) * INKLESS_RENDER_SCALE),
      Math.round(pageWidthPt * INKLESS_RENDER_SCALE),
      Math.round(pageHeightPt * INKLESS_RENDER_SCALE),
      0,
      0,
    )
    const px = bitmapToRgba(m, bitmap)
    if (!px) return true
    return convert('extract.ink', px.rgba)
  } finally {
    m._FPDFBitmap_Destroy(bitmap)
  }
}

type RawGlyph = Pick<
  PdfChar,
  | 'code'
  | 'box'
  | 'looseBox'
  | 'originX'
  | 'originY'
  | 'fontSize'
  | 'fontWeight'
  | 'fontFamily'
  | 'italic'
  | 'angle'
  | 'color'
  | 'isGenerated'
  | 'isHyphen'
  | 'pdfCharIndex'
  | 'textObjId'
> & { renderMode: number; matrix?: number[]; nameWeight: PsNameWeight }
function readChars(m: PdfiumModule, textPage: number): RawGlyph[] {
  const count = m._FPDFText_CountChars(textPage)
  const chars: RawGlyph[] = []
  if (count <= 0) return chars
  if (count > 200_000) throw new RangeError('PDF glyph limit exceeded')

  // 8-byte-aligned scratch: 4 doubles for the char box, 2 for the origin,
  // 4 uints for the color, 4 floats for the loose box, 6 for the matrix
  const d4 = allocate(m, 6 * 8 + 14 * 4)
  const d2 = d4 + 4 * 8
  const u4 = d2 + 2 * 8
  const f4 = u4 + 4 * 4
  const f6 = f4 + 4 * 4
  // font info is per text object; chars of one object share it
  const fontCache = new Map<number, FontInfo | null>()
  const objSerial = new Map<number, number>()
  // render mode is per text object too (invisible text = PDF Tr 3/7, the way
  // Word exports hidden formatting marks like section-break labels)
  const renderModeCache = new Map<number, number>()
  let lastFont: FontInfo = { family: '', italic: false, nameWeight: null }
  try {
    for (let i = 0; i < count; i++) {
      const code = m._FPDFText_GetUnicode(textPage, i)
      if (!m._FPDFText_GetCharBox(textPage, i, d4, d4 + 8, d4 + 16, d4 + 24)) continue
      const box: Rect = {
        x0: m.HEAPF64[d4 >> 3]!,
        x1: m.HEAPF64[(d4 >> 3) + 1]!,
        y0: m.HEAPF64[(d4 >> 3) + 2]!,
        y1: m.HEAPF64[(d4 >> 3) + 3]!,
      }
      // FS_RECTF: left, top, right, bottom
      let looseBox = box
      if (m._FPDFText_GetLooseCharBox(textPage, i, f4)) {
        looseBox = {
          x0: m.HEAPF32[f4 >> 2]!,
          y1: m.HEAPF32[(f4 >> 2) + 1]!,
          x1: m.HEAPF32[(f4 >> 2) + 2]!,
          y0: m.HEAPF32[(f4 >> 2) + 3]!,
        }
      }
      let originX = box.x0
      let originY = box.y0
      if (m._FPDFText_GetCharOrigin(textPage, i, d2, d2 + 8)) {
        originX = m.HEAPF64[d2 >> 3]!
        originY = m.HEAPF64[(d2 >> 3) + 1]!
      }
      const obj = m._FPDFText_GetTextObject(textPage, i)
      let serial = objSerial.get(obj)
      if (serial === undefined) {
        serial = objSerial.size
        objSerial.set(obj, serial)
      }
      let font = fontCache.get(obj)
      if (font === undefined) {
        font = readCharFontInfo(m, textPage, i)
        fontCache.set(obj, font)
      }
      if (font) lastFont = font
      let renderMode = renderModeCache.get(obj)
      if (renderMode === undefined) {
        renderMode = obj ? m._FPDFTextObj_GetTextRenderMode(obj) : -1
        renderModeCache.set(obj, renderMode)
      }

      let color = '000000'
      if (m._FPDFText_GetFillColor(textPage, i, u4, u4 + 4, u4 + 8, u4 + 12)) {
        color = toHexColor(
          m.HEAPU32[u4 >> 2]!,
          m.HEAPU32[(u4 >> 2) + 1]!,
          m.HEAPU32[(u4 >> 2) + 2]!,
        )
      }
      const matrix = m._FPDFText_GetMatrix(textPage, i, f6)
        ? Array.from(m.HEAPF32.subarray(f6 >> 2, (f6 >> 2) + 4))
        : undefined
      const info = font ?? lastFont
      chars.push({
        code,
        box,
        looseBox,
        originX,
        originY,
        matrix,
        renderMode,
        angle: m._FPDFText_GetCharAngle(textPage, i),
        fontSize: m._FPDFText_GetFontSize(textPage, i),
        fontWeight: m._FPDFText_GetFontWeight(textPage, i),
        nameWeight: info.nameWeight,
        fontFamily: info.family,
        italic: info.italic,
        color,
        isGenerated: m._FPDFText_IsGenerated(textPage, i) === 1,

        isHyphen: m._FPDFText_IsHyphen(textPage, i) === 1,

        pdfCharIndex: i,
        textObjId: serial,
      })
    }
  } finally {
    m._free(d4)
  }
  return chars
}

/** Copy a PDFium bitmap out of the heap as tightly-packed RGBA. */
function boundedBitmap(m: PdfiumModule, width: number, height: number, alpha: number): number {
  if (
    !Number.isSafeInteger(width * height) ||
    width <= 0 ||
    height <= 0 ||
    width * height > RENDER_MAX_TOTAL_PX
  )
    return 0
  return m._FPDFBitmap_Create(width, height, alpha)
}

function bitmapToRgba(
  m: PdfiumModule,
  bitmap: number,
): { rgba: Uint8Array; width: number; height: number } | null {
  const width = m._FPDFBitmap_GetWidth(bitmap)
  const height = m._FPDFBitmap_GetHeight(bitmap)
  const stride = m._FPDFBitmap_GetStride(bitmap)
  const format = m._FPDFBitmap_GetFormat(bitmap)
  const buffer = m._FPDFBitmap_GetBuffer(bitmap)
  if (width <= 0 || height <= 0 || !buffer) return null
  if (stride <= 0 || width * height > 24_000_000 || stride * height > 128 * 1024 * 1024) return null
  const rgba = convert<Uint8Array | null>(
    'extract.rgba',
    m.HEAPU8.subarray(buffer, buffer + height * stride),
    width,
    height,
    stride,
    format,
  )
  return rgba ? { rgba, width, height } : null
}

function readImages(
  m: PdfiumModule,
  doc: number,
  page: number,
  /** objects below this index are baked into the background stack (P9 B/P16 B) */
  skipBelowIndex = 0,
  /** pre-extraction drop test — skipping here saves the decode itself (P28):
   * a searchable scan's page-covering tiles would only be filtered out again */
  skipBox?: (box: Rect) => boolean,
  /** page /Rotate in quarter turns: GetRenderedBitmap ignores it, so the pixels
   * turn here to land upright in the display-space box (P27) */
  rotation = 0,
  /** when a box alone guarantees a scanned page whose images will be discarded,
   * keep its geometry without decoding/PNG-encoding the scan bitmap */
  skipPayloadBox?: (box: Rect) => boolean,
): ExtractedImage[] {
  const images: ExtractedImage[] = []
  let mediaRemaining = 128 * 1024 * 1024
  const count = m._FPDFPage_CountObjects(page)
  let objectsRemaining = 500_000
  const f6 = allocate(m, 6 * 4)
  const readMatrix = (obj: number): Matrix => {
    if (!m._FPDFPageObj_GetMatrix(obj, f6)) return IDENTITY
    const base = f6 >> 2
    return [
      m.HEAPF32[base]!,
      m.HEAPF32[base + 1]!,
      m.HEAPF32[base + 2]!,
      m.HEAPF32[base + 3]!,
      m.HEAPF32[base + 4]!,
      m.HEAPF32[base + 5]!,
    ]
  }
  // slide/report exporters wrap page art in form XObjects (P29 E) — a
  // top-level-only walk ships those pages imageless. Nested boxes come from
  // the composed matrix over the image's unit square. The walk carries the
  // accumulated clip region and the nearest readable constant alpha (P34):
  // a photo drawn through `/GS gs` with ca 0.15 is a pale wash on the page,
  // and emitting its raw pixels ships it back at full saturation.
  const visit = (
    obj: number,
    parent: Matrix | null,
    depth: number,
    z: number,
    clip: Rect | null,
    gsAlpha: number,
  ): void => {
    const type = m._FPDFPageObj_GetType(obj)
    if (--objectsRemaining < 0) throw new RangeError('PDF object limit exceeded')
    const ownClip = objectClipBox(m, obj)
    if (ownClip) {
      const mapped = mapRectByMatrix(parent ?? IDENTITY, ownClip)
      clip = clip === null ? mapped : intersectRects(clip, mapped)
      if (clip === null) return // fully clipped out
    }
    if (type === FPDF_PAGEOBJ_FORM) {
      if (
        depth >= FORM_RECURSION_MAX ||
        typeof m._FPDFFormObj_CountObjects !== 'function' ||
        typeof m._FPDFFormObj_GetObject !== 'function'
      ) {
        return
      }
      const formMatrix = composeMatrix(parent ?? IDENTITY, readMatrix(obj))
      const alpha = objectFillAlpha(m, obj) ?? gsAlpha
      const children = m._FPDFFormObj_CountObjects(obj)
      for (let c = 0; c < children; c++) {
        const child = m._FPDFFormObj_GetObject!(obj, c)
        if (child) visit(child, formMatrix, depth + 1, z, clip, alpha)
      }
      return
    }
    if (type !== FPDF_PAGEOBJ_IMAGE) return
    const own = readMatrix(obj)
    let bounds: Rect | null = null
    if (parent === null) {
      if (!m._FPDFPageObj_GetBounds(obj, f6, f6 + 4, f6 + 8, f6 + 12)) return
      bounds = {
        x0: m.HEAPF32[f6 >> 2]!,
        y0: m.HEAPF32[(f6 >> 2) + 1]!,
        x1: m.HEAPF32[(f6 >> 2) + 2]!,
        y1: m.HEAPF32[(f6 >> 2) + 3]!,
      }
    }
    const alpha = objectFillAlpha(m, obj) ?? gsAlpha
    const placement = convert<{
      box: Rect
      cropBox: Rect | null
      crop: CropWindow | null
      mirror: Mirror
    } | null>('extract.placement', own, parent, bounds, clip, alpha)
    if (!placement) return
    const { box, cropBox, crop, mirror } = placement
    const effectiveBox = cropBox ?? box
    if (skipBox?.(effectiveBox)) return
    if (skipPayloadBox !== undefined && skipPayloadBox(effectiveBox)) {
      const probed = probeScanImagePayload(m, doc, page, obj, box, crop, alpha, rotation, mirror)
      if (probed) {
        images.push({
          box: effectiveBox,
          data: new Uint8Array(0),
          mime: 'image/png',
          pixelWidth: probed.pixelWidth,
          pixelHeight: probed.pixelHeight,
          z,
        })
      }
      return
    }
    const image = extractImagePayload(m, doc, page, obj, box, crop, alpha, rotation, mirror)
    if (image) {
      mediaRemaining -= image.data.byteLength
      if (mediaRemaining < 0) throw new RangeError('PDF image limit exceeded')
      images.push({ ...image, ...(cropBox ? { box: cropBox } : {}), z })
    }
  }
  try {
    for (let i = skipBelowIndex; i < count; i++) {
      const obj = m._FPDFPage_GetObject(page, i)
      if (obj) visit(obj, null, 0, i, null, 255)
    }
  } finally {
    m._free(f6)
  }
  return images
}

function imageFilters(m: PdfiumModule, obj: number): string[] {
  const count = m._FPDFImageObj_GetImageFilterCount(obj)
  const filters: string[] = []
  for (let i = 0; i < count; i++) {
    const needed = m._FPDFImageObj_GetImageFilter(obj, i, 0, 0)
    if (needed <= 0) continue
    withAlloc(m, needed, (buf) => {
      m._FPDFImageObj_GetImageFilter(obj, i, buf, needed)
      filters.push(utf8Decoder.decode(m.HEAPU8.subarray(buf, buf + needed - 1)))
    })
  }
  return filters
}

function rgbaHasTransparency(rgba: Uint8Array): boolean {
  return convert<number>('extract.transparent', rgba, 1) > 0
}

/**
 * total-pixel ceiling for one image render: GetRenderedBitmap follows the
 * object matrix, and a scan tile placed with a huge matrix asks the wasm heap
 * for gigabytes (hard 2GiB limit) — the alloc fails and the image silently
 * vanishes. Beyond the cap the matrix is pre-scaled DOWN instead (a
 * downsampled embed always beats a dropped one).
 */
const RENDER_MAX_TOTAL_PX = 24_000_000

function withRenderedImageBitmap<T>(
  m: PdfiumModule,
  doc: number,
  page: number,
  obj: number,
  scale: number,
  fn: (bitmap: number) => T,
): T | null {
  // clamp the requested scale so the output stays under the total-pixel cap
  const extents = withAlloc(m, 6 * 4, (f6) => {
    if (!m._FPDFPageObj_GetMatrix(obj, f6)) return null
    const v = m.HEAPF32.subarray(f6 >> 2, (f6 >> 2) + 6)
    return { w: Math.hypot(v[0]!, v[1]!), h: Math.hypot(v[2]!, v[3]!) }
  })
  if (extents !== null) {
    const outPx = extents.w * extents.h * scale * scale
    if (outPx > RENDER_MAX_TOTAL_PX) {
      scale = Math.sqrt(RENDER_MAX_TOTAL_PX / Math.max(1, extents.w * extents.h))
    }
  }
  const restore =
    scale !== 1
      ? withAlloc(m, 6 * 4, (f6) => {
          if (!m._FPDFPageObj_GetMatrix(obj, f6)) return null
          const base = f6 >> 2
          const orig = Array.from(m.HEAPF32.subarray(base, base + 6)) as number[]
          // scale extents only (a,b,c,d) — the bitmap size follows the
          // transformed bbox extents, translation does not matter
          for (let i = 0; i < 4; i++) m.HEAPF32[base + i] = orig[i]! * scale
          m._FPDFPageObj_SetMatrix(obj, f6)
          return orig
        })
      : null
  try {
    const bitmap = m._FPDFImageObj_GetRenderedBitmap(doc, page, obj)
    if (!bitmap) return null
    try {
      return fn(bitmap)
    } finally {
      m._FPDFBitmap_Destroy(bitmap)
    }
  } finally {
    if (restore) {
      withAlloc(m, 6 * 4, (f6) => {
        const base = f6 >> 2
        for (let i = 0; i < 6; i++) m.HEAPF32[base + i] = restore[i]!
        m._FPDFPageObj_SetMatrix(obj, f6)
      })
    }
  }
}

/**
 * Render the image object through PDFium (transforms + soft masks applied).
 * GetRenderedBitmap sizes its output from the object matrix (device size); for
 * a transparent image that PNG is the ONLY payload we can emit, so when the
 * natural pixel size is clearly larger the matrix is temporarily scaled up to
 * render near natural resolution, then restored.
 */
function renderImageObjRgba(
  m: PdfiumModule,
  doc: number,
  page: number,
  obj: number,
  scale: number,
): { rgba: Uint8Array; width: number; height: number } | null {
  return withRenderedImageBitmap(m, doc, page, obj, scale, (bitmap) => bitmapToRgba(m, bitmap))
}

function readRenderedBitmapSize(
  m: PdfiumModule,
  doc: number,
  page: number,
  obj: number,
  scale: number,
): { width: number; height: number } | null {
  return withRenderedImageBitmap(m, doc, page, obj, scale, (bitmap) => {
    const width = m._FPDFBitmap_GetWidth(bitmap)
    const height = m._FPDFBitmap_GetHeight(bitmap)
    const format = m._FPDFBitmap_GetFormat(bitmap)
    const buffer = m._FPDFBitmap_GetBuffer(bitmap)
    if (
      width <= 0 ||
      height <= 0 ||
      !buffer ||
      (format !== BITMAP_FORMAT_BGRA &&
        format !== BITMAP_FORMAT_BGRX &&
        format !== BITMAP_FORMAT_BGR &&
        format !== BITMAP_FORMAT_GRAY)
    ) {
      return null
    }
    return { width, height }
  })
}

/**
 * Verify that a page-covering image object actually decodes via PDFium (or raw
 * JPEG passthrough) without copying its RGBA buffer or PNG-encoding it, so a
 * broken image object never misclassifies an editable page as scanned.
 */
function probeScanImagePayload(
  m: PdfiumModule,
  doc: number,
  page: number,
  obj: number,
  box: Rect,
  crop: CropWindow | null,
  gsAlpha: number,
  rotation: number,
  mirror: Mirror,
): { pixelWidth: number; pixelHeight: number } | null {
  const [naturalW, naturalH] = withAlloc(m, 8, (p) =>
    m._FPDFImageObj_GetImagePixelSize(obj, p, p + 4)
      ? [m.HEAPU32[p >> 2]!, m.HEAPU32[(p >> 2) + 1]!]
      : [0, 0],
  )
  let rendered = readRenderedBitmapSize(m, doc, page, obj, 1)
  if (!rendered) {
    const filters = imageFilters(m, obj)
    const needsSurgery =
      crop !== null || gsAlpha < IMAGE_OPAQUE_ALPHA || rotation !== 0 || mirror.x || mirror.y
    if (!needsSurgery && filters.length === 1 && filters[0] === 'DCTDecode') {
      const raw = tryRawJpeg(m, obj, box, naturalW, naturalH)
      if (raw) return { pixelWidth: raw.pixelWidth, pixelHeight: raw.pixelHeight }
    }
    return null
  }
  if (crop !== null) {
    // Match extractImagePayload: when a Form XObject places an image with a tiny
    // local matrix (e.g. 1x1) and scales the form up, scale-1 renders a 1px bitmap
    // where fractional cropping collapses to empty; upscale before validating crop.
    const scale = convert<number>(
      'extract.gain',
      rendered.width,
      rendered.height,
      naturalW,
      naturalH,
    )
    if (scale > 1) rendered = readRenderedBitmapSize(m, doc, page, obj, scale) ?? rendered
    const dims = convert<[number, number] | null>(
      'extract.dimensions',
      crop,
      rendered.width,
      rendered.height,
      rotation,
    )
    return dims ? { pixelWidth: dims[0], pixelHeight: dims[1] } : null
  }
  return { pixelWidth: naturalW || rendered.width, pixelHeight: naturalH || rendered.height }
}

/**
 * Component count from a JPEG's SOF segment, or 0 when unparseable. Word
 * renders 4-component (CMYK/YCCK) JPEGs as black/inverted slabs, so only
 * 1- and 3-component streams may embed raw — others re-encode via the
 * rendered RGBA (P29 A).
 */
export function jpegSofComponents(data: Uint8Array): number {
  return convert('extract.jpeg', data)
}
/** raw JPEG passthrough for a single-DCT image object; null = not eligible */
function tryRawJpeg(
  m: PdfiumModule,
  obj: number,
  box: Rect,
  naturalW: number,
  naturalH: number,
): ExtractedImage | null {
  const size = m._FPDFImageObj_GetImageDataRaw(obj, 0, 0)
  if (size <= 0 || size > 128 * 1024 * 1024 || naturalW <= 0 || naturalH <= 0) return null
  const data = withAlloc(m, size, (buf) => {
    m._FPDFImageObj_GetImageDataRaw(obj, buf, size)
    return Uint8Array.from(m.HEAPU8.subarray(buf, buf + size))
  })
  const components = jpegSofComponents(data)
  if (components !== 1 && components !== 3) return null
  return { box, data, mime: 'image/jpeg', pixelWidth: naturalW, pixelHeight: naturalH }
}

function extractImagePayload(
  m: PdfiumModule,
  doc: number,
  page: number,
  obj: number,
  box: Rect,
  crop: CropWindow | null = null,
  gsAlpha = 255,
  rotation = 0,
  mirror: Mirror = { x: false, y: false },
): ExtractedImage | null {
  const [naturalW, naturalH] = withAlloc(m, 8, (p) => {
    return m._FPDFImageObj_GetImagePixelSize(obj, p, p + 4)
      ? [m.HEAPU32[p >> 2]!, m.HEAPU32[(p >> 2) + 1]!]
      : [0, 0]
  })

  // Render first (transforms + soft masks applied) — the alpha channel decides
  // the payload. A masked image embedded as its bare base stream shows the
  // matte (usually black) where the PDF was transparent (P9 A).
  let px = renderImageObjRgba(m, doc, page, obj, 1)
  const transparent = px !== null && rgbaHasTransparency(px.rgba)

  // Plain DCT-encoded OPAQUE images: the raw stream already IS a JPEG file —
  // embed as-is at natural resolution. (Multi-filter chains like Flate+DCT are
  // not raw JPEG, and transparent JPEGs must carry their mask via PNG; a
  // cropped or constant-alpha-washed image needs pixel surgery — P34.)
  const filters = imageFilters(m, obj)
  const needsSurgery =
    crop !== null || gsAlpha < IMAGE_OPAQUE_ALPHA || rotation !== 0 || mirror.x || mirror.y
  if (!transparent && !needsSurgery && filters.length === 1 && filters[0] === 'DCTDecode') {
    const raw = tryRawJpeg(m, obj, box, naturalW, naturalH)
    if (raw) return raw
  }

  if (!px) return null
  // PNG-payload image rendered well below its natural resolution → re-render
  // scaled up so the PNG keeps the source detail (the raw passthrough above
  // already carries full resolution for eligible JPEGs). Either axis counts:
  // a scan drawn with a quarter-turn matrix maps its tall side onto the
  // device width, and judging the width alone halved its resolution.
  const scale = convert<number>('extract.gain', px.width, px.height, naturalW, naturalH)
  if (scale > 1) px = renderImageObjRgba(m, doc, page, obj, scale) ?? px
  const rendered = convert<{ data: Uint8Array; width: number; height: number } | null>(
    'extract.image',
    px.rgba,
    px.width,
    px.height,
    { mirror, crop, alpha: gsAlpha, rotation },
  )
  if (!rendered) return null
  return {
    box,
    data: rendered.data,
    mime: 'image/png',
    pixelWidth: rendered.width,
    pixelHeight: rendered.height,
  }
}

/** FS_MATRIX as a tuple: page = (a·x + c·y + e, b·x + d·y + f) */
type Matrix = [number, number, number, number, number, number]
const IDENTITY: Matrix = [1, 0, 0, 1, 0, 0]

/** outer ∘ inner: apply `inner` first, then `outer` */
function composeMatrix(outer: Matrix, inner: Matrix): Matrix {
  return convert('extract.compose', outer, inner)
}
function mapRectByMatrix(matrix: Matrix, box: Rect): Rect {
  return convert('extract.map', matrix, box)
}
function intersectRects(a: Rect, b: Rect): Rect | null {
  const x0 = Math.max(a.x0, b.x0)
  const y0 = Math.max(a.y0, b.y0)
  const x1 = Math.min(a.x1, b.x1)
  const y1 = Math.min(a.y1, b.y1)
  return x1 > x0 && y1 > y0 ? { x0, y0, x1, y1 } : null
}

// ── clip-region bounds (P34) ──
// Object bounds routinely lie about the painted extent: a card's accent bar
// is authored as a card-sized rect CLIPPED to its top sliver, and reading the
// bare bounds turns it into a giant slab over the card. A clip region is the
// INTERSECTION of its paths, so intersecting the per-path bboxes yields a
// safe outer bound on where the object can paint.

/**
 * Bounds of the object's clip region, in the space the object is placed in
 * (page space for top-level objects, the form's space for form children —
 * map through the PARENT matrix, not the object's own). null = no usable
 * clip info (keep the object as-is); bezier control points overshoot their
 * curve so the box only ever errs OUTWARD, never cutting real paint.
 */
function objectClipBox(m: PdfiumModule, obj: number): Rect | null {
  if (
    typeof m._FPDFPageObj_GetClipPath !== 'function' ||
    typeof m._FPDFClipPath_CountPaths !== 'function' ||
    typeof m._FPDFClipPath_CountPathSegments !== 'function' ||
    typeof m._FPDFClipPath_GetPathSegment !== 'function'
  ) {
    return null
  }
  const clip = m._FPDFPageObj_GetClipPath(obj)
  if (!clip) return null
  const paths = m._FPDFClipPath_CountPaths(clip)
  if (paths <= 0) return null
  return withAlloc(m, 2 * 4, (f2) => {
    let box: Rect | null = null
    for (let p = 0; p < paths; p++) {
      const segs = m._FPDFClipPath_CountPathSegments!(clip, p)
      if (segs <= 0) return null // unreadable path — no safe claim about the region
      let x0 = Infinity
      let y0 = Infinity
      let x1 = -Infinity
      let y1 = -Infinity
      for (let s = 0; s < segs; s++) {
        const seg = m._FPDFClipPath_GetPathSegment!(clip, p, s)
        if (!seg || !m._FPDFPathSegment_GetPoint(seg, f2, f2 + 4)) continue
        const px = m.HEAPF32[f2 >> 2]!
        const py = m.HEAPF32[(f2 >> 2) + 1]!
        if (px < x0) x0 = px
        if (py < y0) y0 = py
        if (px > x1) x1 = px
        if (py > y1) y1 = py
      }
      if (x0 > x1) return null
      box = box === null ? { x0, y0, x1, y1 } : intersectRects(box, { x0, y0, x1, y1 })
      if (box === null) return { x0: 0, y0: 0, x1: 0, y1: 0 } // empty region — nothing paints
    }
    return box
  })
}

/**
 * General-state fill alpha (0–255) the object paints with, or null when the
 * color API has nothing for it. PDFium composes the parse-time graphics state
 * down into form children, so a readable value already includes ancestors —
 * a NEARER readable value replaces (never multiplies) an inherited one.
 */
function objectFillAlpha(m: PdfiumModule, obj: number): number | null {
  return withAlloc(m, 4 * 4, (u4) =>
    m._FPDFPageObj_GetFillColor(obj, u4, u4 + 4, u4 + 8, u4 + 12)
      ? m.HEAPU32[(u4 >> 2) + 3]!
      : null,
  )
}

/** … and below this they carry the wash into their PNG alpha channel (P34) */
const IMAGE_OPAQUE_ALPHA = 250

/** fractional crop window measured from the page-space top-left of the box */
interface CropWindow {
  left: number
  top: number
  right: number
  bottom: number
}

/** rotate a bitmap by `turns` clockwise quarter turns (PDF /Rotate semantics) */
export function rotateRgbaQuarter(
  px: { rgba: Uint8Array; width: number; height: number },
  turns: number,
): { rgba: Uint8Array; width: number; height: number } {
  const t = ((turns % 4) + 4) % 4
  if (t === 0) return px
  return convert('extract.transform', px.rgba, px.width, px.height, { rotate: t })
}
/** which axes of a rendered image run opposite to the page (mirroring form matrix) */
export interface Mirror {
  x: boolean
  y: boolean
}

/**
 * Axes along which the render frame (the image's own matrix) runs opposite to
 * the page frame (the composed matrix). Only axis-aligned frames can mirror: a
 * rotated form leaves both diagonals near zero, which is no sign flip at all.
 */
export function mirrorBetweenFrames(own: Matrix, composed: Matrix): Mirror {
  return convert('extract.mirror', own, composed)
}

/** mirror an RGBA render along the flagged axes so row 0 / column 0 face the page's top-left */
export function mirrorRgba(
  px: { rgba: Uint8Array; width: number; height: number },
  mirror: Mirror,
): { rgba: Uint8Array; width: number; height: number } {
  if (!mirror.x && !mirror.y) return px
  return convert('extract.transform', px.rgba, px.width, px.height, { mirror })
}

/** crop an RGBA render to a fractional window (row 0 = page-space top) */
export function cropRgba(
  px: { rgba: Uint8Array; width: number; height: number },
  crop: CropWindow,
): { rgba: Uint8Array; width: number; height: number } | null {
  return convert('extract.transform', px.rgba, px.width, px.height, { crop })
}

/** nested form XObjects deeper than this are ignored (malformed/pathological) */
const FORM_RECURSION_MAX = 4

/**
 * Read page path objects as raw polylines in page space (object matrix
 * applied). Bezier subpaths are kept but flagged; the analysis layer's shape
 * normalization decides what becomes a Stroke/Fill and what is ignored.
 * Form XObjects are entered recursively (P14 C): PowerPoint's PDF export
 * wraps divider lines in forms, and a top-level-only walk never sees them.
 */
type PdfPath = Omit<RawPath, 'subpaths'> & {
  matrix: Matrix
  segments: Array<[number, number, number, boolean]>
}
function readPaths(m: PdfiumModule, page: number, skipBelowIndex = 0): PdfPath[] {
  const paths: PdfPath[] = []
  let remaining = 1_500_000
  const count = m._FPDFPage_CountObjects(page)
  let objectsRemaining = 500_000
  // scratch: 6 matrix floats / 2 point floats / 4 color uints / 2 drawmode ints share buffers
  const f6 = allocate(m, 10 * 4)
  const u4 = f6 + 6 * 4

  const readMatrix = (obj: number): Matrix => {
    if (!m._FPDFPageObj_GetMatrix(obj, f6)) return IDENTITY
    const base = f6 >> 2
    return [
      m.HEAPF32[base]!,
      m.HEAPF32[base + 1]!,
      m.HEAPF32[base + 2]!,
      m.HEAPF32[base + 3]!,
      m.HEAPF32[base + 4]!,
      m.HEAPF32[base + 5]!,
    ]
  }

  const visit = (
    obj: number,
    parent: Matrix,
    depth: number,
    z: number,
    clip: Rect | null,
  ): void => {
    const type = m._FPDFPageObj_GetType(obj)
    // the accumulated clip region bounds where this object can paint (P34)
    if (--objectsRemaining < 0) throw new RangeError('PDF object limit exceeded')
    const ownClip = objectClipBox(m, obj)
    if (ownClip) {
      const mapped = mapRectByMatrix(parent, ownClip)
      clip = clip === null ? mapped : intersectRects(clip, mapped)
      if (clip === null) return // fully clipped out
    }
    if (type === FPDF_PAGEOBJ_FORM) {
      if (
        depth >= FORM_RECURSION_MAX ||
        typeof m._FPDFFormObj_CountObjects !== 'function' ||
        typeof m._FPDFFormObj_GetObject !== 'function'
      ) {
        return
      }
      // children live in the form's own space; its matrix maps into `parent`
      const formMatrix = composeMatrix(parent, readMatrix(obj))
      const children = m._FPDFFormObj_CountObjects(obj)
      for (let i = 0; i < children; i++) {
        const child = m._FPDFFormObj_GetObject!(obj, i)
        if (child) visit(child, formMatrix, depth + 1, z, clip)
      }
      return
    }
    if (type !== FPDF_PAGEOBJ_PATH) return

    let filled = false
    let stroked = false
    if (m._FPDFPath_GetDrawMode(obj, u4, u4 + 4)) {
      filled = (m.HEAPU32[u4 >> 2]! | 0) !== 0
      stroked = m.HEAPU32[(u4 >> 2) + 1]! !== 0
    }
    if (!filled && !stroked) return // invisible (clip-only) path

    const matrix = composeMatrix(parent, readMatrix(obj))

    const readColor = (fn: (o: number, r: number, g: number, b: number, a: number) => number) => {
      if (!fn(obj, u4, u4 + 4, u4 + 8, u4 + 12)) return '000000'
      return toHexColor(m.HEAPU32[u4 >> 2]!, m.HEAPU32[(u4 >> 2) + 1]!, m.HEAPU32[(u4 >> 2) + 2]!)
    }
    let fillAlpha = 255
    const fillColor = (() => {
      if (!m._FPDFPageObj_GetFillColor(obj, u4, u4 + 4, u4 + 8, u4 + 12)) return '000000'
      fillAlpha = m.HEAPU32[(u4 >> 2) + 3]! // P10 C: translucent fills are glows, not shading
      return toHexColor(m.HEAPU32[u4 >> 2]!, m.HEAPU32[(u4 >> 2) + 1]!, m.HEAPU32[(u4 >> 2) + 2]!)
    })()
    const strokeColor = readColor(m._FPDFPageObj_GetStrokeColor.bind(m))
    let strokeWidth = 1
    if (m._FPDFPageObj_GetStrokeWidth(obj, f6)) strokeWidth = m.HEAPF32[f6 >> 2]!
    const segments: PdfPath['segments'] = []
    const segCount = m._FPDFPath_CountSegments(obj)
    remaining -= Math.max(0, segCount)
    if (remaining < 0) throw new RangeError('PDF path segment limit exceeded')
    for (let s = 0; s < segCount; s++) {
      const seg = m._FPDFPath_GetPathSegment(obj, s)
      if (!seg) continue
      const type = m._FPDFPathSegment_GetType(seg)
      if (!m._FPDFPathSegment_GetPoint(seg, f6, f6 + 4)) continue
      const px = m.HEAPF32[f6 >> 2]!
      const py = m.HEAPF32[(f6 >> 2) + 1]!
      segments.push([px, py, type, Boolean(m._FPDFPathSegment_GetClose(seg))])
    }
    if (segments.length === 0) return
    paths.push({
      matrix,
      segments,
      filled,
      stroked,
      fillColor,
      strokeColor,
      strokeWidth,
      fillAlpha,
      z,
      ...(depth > 0 ? { fromForm: true } : {}),
      ...(clip !== null ? { clipBox: clip } : {}),
    })
  }

  try {
    for (let i = skipBelowIndex; i < count; i++) {
      const obj = m._FPDFPage_GetObject(page, i)
      if (obj) visit(obj, IDENTITY, 0, i, null)
    }
  } finally {
    m._free(f6)
  }
  return paths
}

// ── searchable-scan OCR overlay recovery (P27) ──
// OCR tools stamp the recognized text over the scan as render-mode-3
// (invisible) glyphs. Dropping that layer silently empties the page, so when
// nearly ALL body text is invisible AND a page-covering image is present the
// page is a searchable scan: the OCR text is the page's real content.

const TEXT_LOST_MIN_CHARS = 10
const OCR_SCAN_IMAGE_COVER = 0.8

const BG_RENDER_SCALE = 1.5

/** share of meaningfully transparent pixels in the image object's own render */
function imageTransparentShare(m: PdfiumModule, doc: number, page: number, obj: number): number {
  const px = renderImageObjRgba(m, doc, page, obj, 1)
  if (!px) return 0
  return convert('extract.transparent', px.rgba, 4)
}

/** a background-wrapper form may carry at most this many furniture text objects */
const BG_FORM_MAX_TEXT_OBJS = 10

/**
 * Background-wrapper form profile: paint children plus its (few) furniture
 * text objects. Gradient washes hide inside XObjects together with the
 * template's header/footer text — those text handles get buried into the
 * background bake with the rest of the form. A form carrying MORE text is a
 * content wrapper (some generators wrap the whole page) and stays out: baking
 * it would turn the body into pixels. Returns null when not admissible.
 */
function formBgProfile(
  m: PdfiumModule,
  form: number,
  depth = 0,
): { paints: number; textHandles: number[] } | null {
  if (
    depth > 3 ||
    typeof m._FPDFFormObj_CountObjects !== 'function' ||
    typeof m._FPDFFormObj_GetObject !== 'function'
  ) {
    return null
  }
  const children = m._FPDFFormObj_CountObjects(form)
  if (children === 0 || children > 64) return null
  let paints = 0
  const textHandles: number[] = []
  for (let i = 0; i < children; i++) {
    const child = m._FPDFFormObj_GetObject(form, i)
    if (!child) return null
    const type = m._FPDFPageObj_GetType(child)
    if (type === FPDF_PAGEOBJ_TEXT) {
      textHandles.push(child)
      if (textHandles.length > BG_FORM_MAX_TEXT_OBJS) return null
    } else if (type === FPDF_PAGEOBJ_FORM) {
      const sub = formBgProfile(m, child, depth + 1)
      if (sub === null) return null
      paints += sub.paints
      textHandles.push(...sub.textHandles)
      if (textHandles.length > BG_FORM_MAX_TEXT_OBJS) return null
    } else {
      paints++
    }
  }
  return paints > 0 ? { paints, textHandles } : null
}

interface BackgroundObject {
  index: number
  kind: number
  bounds?: Rect
  fill?: number[]
  handles?: number[]
  transparency?: number
}
interface BackgroundStack {
  count: number
  rasterIndices: number[]
  formTextHandles: number[]
  suspectOnly: boolean
  scans: number
  contentBox: Rect | null
  probes: number[]
  patterns: Array<{ index: number; box: Rect; channel: number; probe: number; scale: number }>
}

// Read the object list once. Rust identifies the full-bleed overlays that actually
// need a pixel probe before the host decodes any image.
function detectBackgroundStack(
  m: PdfiumModule,
  doc: number,
  page: number,
  pageBox: Rect,
): BackgroundStack {
  const total = m._FPDFPage_CountObjects(page)
  const objects: BackgroundObject[] = []
  withAlloc(m, 16, (ptr) => {
    const base = ptr >> 2
    for (let i = 0; i < total; i++) {
      const obj = m._FPDFPage_GetObject(page, i)
      if (!obj) continue
      const kind = m._FPDFPageObj_GetType(obj)
      if (kind === FPDF_PAGEOBJ_PATH && !pathPaintsInk(m, obj, ptr)) continue
      const entry: BackgroundObject = { index: i, kind }
      if (m._FPDFPageObj_GetBounds(obj, ptr, ptr + 4, ptr + 8, ptr + 12)) {
        entry.bounds = {
          x0: m.HEAPF32[base]!,
          y0: m.HEAPF32[base + 1]!,
          x1: m.HEAPF32[base + 2]!,
          y1: m.HEAPF32[base + 3]!,
        }
      }
      if (
        kind === FPDF_PAGEOBJ_PATH &&
        m._FPDFPath_GetDrawMode(obj, ptr, ptr + 4) &&
        m.HEAPU32[base] &&
        m._FPDFPageObj_GetFillColor(obj, ptr, ptr + 4, ptr + 8, ptr + 12)
      ) {
        entry.fill = Array.from(m.HEAPU32.subarray(base, base + 4))
      }
      if (kind === FPDF_PAGEOBJ_FORM) entry.handles = formBgProfile(m, obj)?.textHandles
      objects.push(entry)
    }
  })
  const plan = convert<BackgroundStack>('extract.background', objects, pageBox)
  if (!plan.probes.length) return plan
  const probes = new Set(plan.probes)
  for (const entry of objects) {
    if (probes.has(entry.index))
      entry.transparency = imageTransparentShare(
        m,
        doc,
        page,
        m._FPDFPage_GetObject(page, entry.index),
      )
  }
  return convert('extract.background', objects, pageBox)
}

// ── pattern-filled paths (P35) ──
// CSS gradients print as PATHS filled with a shading/tiling PATTERN. PDFium's
// color API cannot voice a pattern: CPDF_ColorState::SetPattern reports a
// shading pattern as white and a colored tiling pattern as 0xBFBFBF, so the
// gradient cover/card reached the fill pool as a plain white/grey rectangle
// and was dropped (or shaded flat grey). Paths reporting exactly those
// fallback colors are probed with a tiny render of the object alone; the ones
// whose pixels disagree with the reported color rasterize transparent into
// the image stream and leave the path stream.

const PATTERN_MAX_PROBES = 48

/** render one top-level object alone, transparent, cropped to `region` at `scale` */
function renderObjectAloneRgba(
  m: PdfiumModule,
  doc: number,
  pageIndex: number,
  index: number,
  region: Rect,
  scale: number,
): { rgba: Uint8Array; width: number; height: number } | null {
  const page = m._FPDF_LoadPage(doc, pageIndex)
  if (!page) return null
  try {
    const total = m._FPDFPage_CountObjects(page)
    for (let i = total - 1; i >= 0; i--) {
      if (i === index) continue
      const obj = m._FPDFPage_GetObject(page, i)
      if (obj && m._FPDFPage_RemoveObject(page, obj)) m._FPDFPageObj_Destroy(obj)
    }
    const pageWidthPt = m._FPDF_GetPageWidthF(page)
    const pageHeightPt = m._FPDF_GetPageHeightF(page)
    const width = Math.max(1, Math.round((region.x1 - region.x0) * scale))
    const height = Math.max(1, Math.round((region.y1 - region.y0) * scale))
    const bitmap = boundedBitmap(m, width, height, 1)
    if (!bitmap) return null
    try {
      m._FPDFBitmap_FillRect(bitmap, 0, 0, width, height, 0x00000000)
      m._FPDF_RenderPageBitmap(
        bitmap,
        page,
        Math.round(-region.x0 * scale),
        Math.round(-(pageHeightPt - region.y1) * scale),
        Math.round(pageWidthPt * scale),
        Math.round(pageHeightPt * scale),
        0,
        0,
      )
      return bitmapToRgba(m, bitmap)
    } finally {
      m._FPDFBitmap_Destroy(bitmap)
    }
  } finally {
    m._FPDF_ClosePage(page)
  }
}

/**
 * Probe verdict: 'flat' = the object really is the reported color (a plain
 * white card — stays a path); 'pattern' = its pixels disagree (gradient /
 * tile art — rasterize); 'invisible' = it paints next to nothing (a fully
 * soft-masked layer — drop, it must not survive as a grey rectangle).
 */
function probeVerdict(px: { rgba: Uint8Array }, channel: number): 'flat' | 'pattern' | 'invisible' {
  return convert('extract.probe', px.rgba, channel)
}

/**
 * Pattern-filled paths → transparent bitmaps in the image stream (P35).
 * Returns the images plus the top-level indices readPaths must skip.
 */
function readPatternFills(
  m: PdfiumModule,
  doc: number,
  pageIndex: number,
  candidates: BackgroundStack['patterns'],
  skipBelowIndex: number,
): { images: ExtractedImage[]; consumed: Set<number> } {
  const images: ExtractedImage[] = []
  const consumed = new Set<number>()
  for (const c of candidates
    .filter((c) => c.index >= skipBelowIndex)
    .slice(0, PATTERN_MAX_PROBES)) {
    const probe = renderObjectAloneRgba(m, doc, pageIndex, c.index, c.box, c.probe)
    if (!probe) continue
    const verdict = probeVerdict(probe, c.channel)
    if (process.env['PDF2DOCX_DEBUG_PATTERN'] !== undefined) {
      console.error(
        `[pattern] page ${pageIndex + 1} obj ${c.index} box ${JSON.stringify(c.box)} ch ${c.channel} → ${verdict}`,
      )
    }
    if (verdict === 'invisible') {
      consumed.add(c.index)
      continue
    }
    // 0xBFBFBF is only ever the colored-tiling placeholder — a flat probe
    // means a uniform tile, still not grey
    if (verdict === 'flat' && c.channel !== 0xbf) continue
    const px = renderObjectAloneRgba(m, doc, pageIndex, c.index, c.box, c.scale)
    if (!px) continue
    consumed.add(c.index)
    images.push({
      box: c.box,
      data: encodeRgbaPng(px.rgba, px.width, px.height),
      mime: 'image/png',
      pixelWidth: px.width,
      pixelHeight: px.height,
      z: c.index,
      synthetic: true,
    })
  }
  return { images, consumed }
}

/** handles of text objects buried under the background stack (P16 B) */
function buriedTextObjects(m: PdfiumModule, page: number, stackCount: number): Set<number> {
  const handles = new Set<number>()
  for (let i = 0; i < stackCount; i++) {
    const obj = m._FPDFPage_GetObject(page, i)
    if (obj && m._FPDFPageObj_GetType(obj) === FPDF_PAGEOBJ_TEXT) handles.add(obj)
  }
  return handles
}

/** a path lays visible ink when it fills or strokes with alpha > 0 */
function pathPaintsInk(m: PdfiumModule, obj: number, scratch16: number): boolean {
  if (!m._FPDFPath_GetDrawMode(obj, scratch16, scratch16 + 4)) return false
  const filled = (m.HEAPU32[scratch16 >> 2]! | 0) !== 0
  const stroked = (m.HEAPU32[(scratch16 >> 2) + 1]! | 0) !== 0
  if (
    filled &&
    m._FPDFPageObj_GetFillColor(obj, scratch16, scratch16 + 4, scratch16 + 8, scratch16 + 12) &&
    m.HEAPU32[(scratch16 >> 2) + 3]! > 0
  ) {
    return true
  }
  if (
    stroked &&
    m._FPDFPageObj_GetStrokeColor(obj, scratch16, scratch16 + 4, scratch16 + 8, scratch16 + 12) &&
    m.HEAPU32[(scratch16 >> 2) + 3]! > 0
  ) {
    return true
  }
  return false
}

/** every sampled channel at/above this = white page, background not worth carrying */
function rgbaIsNearWhite(rgba: Uint8Array): boolean {
  return convert('extract.white', rgba)
}

/**
 * Render only the page's background stack: a SECOND instance of the page is
 * loaded (each FPDF_LoadPage parses its own object list), every object above
 * the stack is removed from that instance, and the remainder renders onto a
 * white-backed bitmap. The shared page dictionary is never regenerated, so
 * the main page instance is unaffected. Near-white results return null.
 */
function renderPageBackground(
  m: PdfiumModule,
  doc: number,
  pageIndex: number,
  stackCount: number,
): PageRender | null {
  const page = m._FPDF_LoadPage(doc, pageIndex)
  if (!page) return null
  try {
    const total = m._FPDFPage_CountObjects(page)
    for (let i = total - 1; i >= stackCount; i--) {
      const obj = m._FPDFPage_GetObject(page, i)
      if (obj && m._FPDFPage_RemoveObject(page, obj)) m._FPDFPageObj_Destroy(obj)
    }
    const width = Math.max(1, Math.round(m._FPDF_GetPageWidthF(page) * BG_RENDER_SCALE))
    const height = Math.max(1, Math.round(m._FPDF_GetPageHeightF(page) * BG_RENDER_SCALE))
    const bitmap = boundedBitmap(m, width, height, 0)
    if (!bitmap) return null
    try {
      m._FPDFBitmap_FillRect(bitmap, 0, 0, width, height, 0xffffffff)
      m._FPDF_RenderPageBitmap(bitmap, page, 0, 0, width, height, 0, 0)
      const px = bitmapToRgba(m, bitmap)
      if (!px || rgbaIsNearWhite(px.rgba)) return null
      return {
        data: encodeRgbaPng(px.rgba, px.width, px.height),
        mime: 'image/png',
        pixelWidth: px.width,
        pixelHeight: px.height,
      }
    } finally {
      m._FPDFBitmap_Destroy(bitmap)
    }
  } finally {
    m._FPDF_ClosePage(page)
  }
}

/** Render the whole page to an opaque white-backed PNG (fallback fidelity path). */
export function renderPagePng(m: PdfiumModule, page: number, scale: number): PageRender | null {
  const width = Math.max(1, Math.round(m._FPDF_GetPageWidthF(page) * scale))
  const height = Math.max(1, Math.round(m._FPDF_GetPageHeightF(page) * scale))
  const bitmap = boundedBitmap(m, width, height, 0)
  if (!bitmap) return null
  try {
    m._FPDFBitmap_FillRect(bitmap, 0, 0, width, height, 0xffffffff)
    m._FPDF_RenderPageBitmap(bitmap, page, 0, 0, width, height, 0, 0)
    const px = bitmapToRgba(m, bitmap)
    if (!px) return null
    return {
      data: encodeRgbaPng(px.rgba, px.width, px.height),
      mime: 'image/png',
      pixelWidth: px.width,
      pixelHeight: px.height,
    }
  } finally {
    m._FPDFBitmap_Destroy(bitmap)
  }
}

/**
 * Render one page region to an opaque PNG (P4 vector-illustration path). The
 * page renders scaled with a negative offset so only the region lands on the
 * bitmap — PDFium clips everything outside it.
 */
export function renderPageRegionPng(
  m: PdfiumModule,
  page: number,
  region: Rect,
  scale: number,
): PageRender | null {
  const pageWidthPt = m._FPDF_GetPageWidthF(page)
  const pageHeightPt = m._FPDF_GetPageHeightF(page)
  const width = Math.max(1, Math.round((region.x1 - region.x0) * scale))
  const height = Math.max(1, Math.round((region.y1 - region.y0) * scale))
  const bitmap = boundedBitmap(m, width, height, 0)
  if (!bitmap) return null
  try {
    m._FPDFBitmap_FillRect(bitmap, 0, 0, width, height, 0xffffffff)
    // device origin is the page's TOP-left corner (y down)
    m._FPDF_RenderPageBitmap(
      bitmap,
      page,
      Math.round(-region.x0 * scale),
      Math.round(-(pageHeightPt - region.y1) * scale),
      Math.round(pageWidthPt * scale),
      Math.round(pageHeightPt * scale),
      0,
      0,
    )
    const px = bitmapToRgba(m, bitmap)
    if (!px) return null
    return {
      data: encodeRgbaPng(px.rgba, px.width, px.height),
      mime: 'image/png',
      pixelWidth: px.width,
      pixelHeight: px.height,
    }
  } finally {
    m._FPDFBitmap_Destroy(bitmap)
  }
}

// ── decor shadings (P19, canvas pages only) ──
// Non-page-covering gradient SHADING objects (slide title bars, accent
// strips) have no path/image representation anywhere in the pipeline and
// were dropped outright. They rasterize here on a TRANSPARENT bitmap so the
// canvas path can pin them at their measured position; the flow path never
// reads the field, so its output is byte-identical.

/** a shading covering at/above this share of the page is background, not decor */
const DECOR_SHADING_MAX_COVER = 0.85
/** ignore sub-2pt slivers (hairline gradient artifacts) */
const DECOR_SHADING_MIN_DIM_PT = 2
const DECOR_RENDER_SCALE = 2

/** rasterize the page's decor shadings (transparent bg), one image per object */
function readShadingDecor(
  m: PdfiumModule,
  doc: number,
  pageIndex: number,
  widthPt: number,
  heightPt: number,
  stackSkip: number,
  vectorRegions: readonly Rect[],
  rotation: number,
  dx: number,
  dy: number,
): ExtractedImage[] {
  const page = m._FPDF_LoadPage(doc, pageIndex)
  if (!page) return []
  try {
    const total = m._FPDFPage_CountObjects(page)
    const keep = new Map<number, Rect>()

    withAlloc(m, 4 * 4, (f4) => {
      for (let i = stackSkip; i < total; i++) {
        const obj = m._FPDFPage_GetObject(page, i)
        if (!obj || m._FPDFPageObj_GetType(obj) !== FPDF_PAGEOBJ_SHADING) continue
        if (!m._FPDFPageObj_GetBounds(obj, f4, f4 + 4, f4 + 8, f4 + 12)) continue
        const rawBox: Rect = {
          x0: m.HEAPF32[f4 >> 2]!,
          y0: m.HEAPF32[(f4 >> 2) + 1]!,
          x1: m.HEAPF32[(f4 >> 2) + 2]!,
          y1: m.HEAPF32[(f4 >> 2) + 3]!,
        }
        shiftRect(rawBox, dx, dy)
        rotateToDisplay(rawBox, rotation, widthPt, heightPt)
        const box: Rect = {
          x0: Math.max(0, rawBox.x0),
          y0: Math.max(0, rawBox.y0),
          x1: Math.min(widthPt, rawBox.x1),
          y1: Math.min(heightPt, rawBox.y1),
        }
        const w = box.x1 - box.x0
        const h = box.y1 - box.y0
        if (w < DECOR_SHADING_MIN_DIM_PT || h < DECOR_SHADING_MIN_DIM_PT) continue
        if (w * h >= DECOR_SHADING_MAX_COVER * widthPt * heightPt) continue
        const cx = (box.x0 + box.x1) / 2
        const cy = (box.y0 + box.y1) / 2
        // a vector-region bitmap already shows it
        if (vectorRegions.some((v) => cx >= v.x0 && cx <= v.x1 && cy >= v.y0 && cy <= v.y1)) {
          continue
        }
        keep.set(i, box)
      }
    })
    if (keep.size === 0) return []
    // strip everything else from this SECOND page instance and render the
    // shadings alone over a fully transparent bitmap
    for (let i = total - 1; i >= 0; i--) {
      if (keep.has(i)) continue
      const obj = m._FPDFPage_GetObject(page, i)
      if (obj && m._FPDFPage_RemoveObject(page, obj)) m._FPDFPageObj_Destroy(obj)
    }
    const bw = Math.max(1, Math.round(widthPt * DECOR_RENDER_SCALE))
    const bh = Math.max(1, Math.round(heightPt * DECOR_RENDER_SCALE))
    const bitmap = boundedBitmap(m, bw, bh, 1)
    if (!bitmap) return []
    try {
      m._FPDFBitmap_FillRect(bitmap, 0, 0, bw, bh, 0x00000000)
      m._FPDF_RenderPageBitmap(bitmap, page, 0, 0, bw, bh, 0, 0)
      const px = bitmapToRgba(m, bitmap)
      if (!px) return []
      const out: ExtractedImage[] = []
      for (const [z, box] of keep) {
        // crop the object's bounds out of the page render (device y is down)
        const cx0 = Math.max(0, Math.floor(box.x0 * DECOR_RENDER_SCALE))
        const cy0 = Math.max(0, Math.floor((heightPt - box.y1) * DECOR_RENDER_SCALE))
        const cw = Math.min(
          px.width - cx0,
          Math.max(1, Math.ceil((box.x1 - box.x0) * DECOR_RENDER_SCALE)),
        )
        const ch = Math.min(
          px.height - cy0,
          Math.max(1, Math.ceil((box.y1 - box.y0) * DECOR_RENDER_SCALE)),
        )
        if (cw <= 0 || ch <= 0) continue
        const cropped = cropRgba(px, {
          left: cx0 / px.width,
          right: 1 - (cx0 + cw) / px.width,
          top: cy0 / px.height,
          bottom: 1 - (cy0 + ch) / px.height,
        })
        if (!cropped) continue
        out.push({
          box,
          data: encodeRgbaPng(cropped.rgba, cw, ch),
          mime: 'image/png',
          pixelWidth: cw,
          pixelHeight: ch,
          z,
        })
      }
      return out
    } finally {
      m._FPDFBitmap_Destroy(bitmap)
    }
  } finally {
    m._FPDF_ClosePage(page)
  }
}

/** Load a page by index and render it whole (P4 low-confidence downgrade path). */
export function renderPageByIndexPng(
  m: PdfiumModule,
  doc: number,
  pageIndex: number,
  scale: number,
): PageRender | null {
  const page = m._FPDF_LoadPage(doc, pageIndex)
  if (!page) return null
  try {
    return renderPagePng(m, page, scale)
  } finally {
    m._FPDF_ClosePage(page)
  }
}

type FormProfile = 'empty' | 'text' | 'paint' | 'mixed'

/** what a form XObject draws: only text (strippable whole), only paint, or a mix */
function formTextProfile(m: PdfiumModule, form: number, depth = 0): FormProfile {
  if (
    depth > 3 ||
    typeof m._FPDFFormObj_CountObjects !== 'function' ||
    typeof m._FPDFFormObj_GetObject !== 'function'
  ) {
    return 'mixed'
  }
  let text = false
  let paint = false
  const children = m._FPDFFormObj_CountObjects(form)
  for (let i = 0; i < children; i++) {
    const child = m._FPDFFormObj_GetObject(form, i)
    if (!child) continue
    const type = m._FPDFPageObj_GetType(child)
    if (type === FPDF_PAGEOBJ_TEXT) text = true
    else if (type === FPDF_PAGEOBJ_FORM) {
      const sub = formTextProfile(m, child, depth + 1)
      if (sub === 'mixed') return 'mixed'
      if (sub === 'text') text = true
      else if (sub === 'paint') paint = true
    } else if (type === FPDF_PAGEOBJ_PATH) {
      // clip-only paths draw nothing (text clipped to its box is still text-only)
      if (withAlloc(m, 16, (scratch) => pathPaintsInk(m, child, scratch))) paint = true
    } else paint = true
    if (text && paint) return 'mixed'
  }
  if (text) return 'text'
  return paint ? 'paint' : 'empty'
}

/**
 * Render a second instance of the page with every text object removed: the
 * absolute-layout graphics-lost remedy paints this under the editable text
 * boxes instead of collapsing the page to one bitmap. Text-only form XObjects
 * go with the text; a form mixing text with paint cannot be split through the
 * public API — such pages return null and the caller keeps the whole-page
 * bitmap rather than doubling the text.
 */
export function renderPageWithoutTextPng(
  m: PdfiumModule,
  doc: number,
  pageIndex: number,
  scale: number,
): PageRender | null {
  const page = m._FPDF_LoadPage(doc, pageIndex)
  if (!page) return null
  try {
    const total = m._FPDFPage_CountObjects(page)
    for (let i = total - 1; i >= 0; i--) {
      const obj = m._FPDFPage_GetObject(page, i)
      if (!obj) continue
      const type = m._FPDFPageObj_GetType(obj)
      let strip = type === FPDF_PAGEOBJ_TEXT
      if (type === FPDF_PAGEOBJ_FORM) {
        const profile = formTextProfile(m, obj)
        if (profile === 'mixed') return null
        strip = profile === 'text'
      }
      if (strip && m._FPDFPage_RemoveObject(page, obj)) m._FPDFPageObj_Destroy(obj)
    }
    return renderPagePng(m, page, scale)
  } finally {
    m._FPDF_ClosePage(page)
  }
}

function probeStructTree(m: PdfiumModule, page: number): boolean {
  const tree = m._FPDF_StructTree_GetForPage(page)
  if (!tree) return false
  const hasChildren = m._FPDF_StructTree_CountChildren(tree) > 0
  m._FPDF_StructTree_Close(tree)
  return hasChildren
}

/** Info-dictionary metadata for the P19 slide prior (Producer/Creator). */
export interface DocMetadata {
  producer?: string
  creator?: string
}

/** one Info-dictionary text field, decoded from PDFium's UTF-16LE buffer */
export function readMetaText(m: PdfiumModule, doc: number, tag: string): string | undefined {
  return withAlloc(m, tag.length + 1, (tagPtr) => {
    for (let i = 0; i < tag.length; i++) m.HEAPU8[tagPtr + i] = tag.charCodeAt(i)
    m.HEAPU8[tagPtr + tag.length] = 0
    const needed = m._FPDF_GetMetaText(doc, tagPtr, 0, 0)
    if (needed <= 2) return undefined
    return withAlloc(m, needed, (buf) => {
      m._FPDF_GetMetaText(doc, tagPtr, buf, needed)
      const text = new TextDecoder('utf-16le')
        .decode(m.HEAPU8.subarray(buf, buf + needed - 2))
        .trim()
      return text.length > 0 ? text : undefined
    })
  })
}

export function readDocMetadata(m: PdfiumModule, doc: number): DocMetadata {
  return {
    producer: readMetaText(m, doc, 'Producer'),
    creator: readMetaText(m, doc, 'Creator'),
  }
}

/**
 * CropBox lower-left origin (P21): PDFium reports page width/height in crop
 * space and renders the crop area, but char/object coordinates stay in
 * absolute user space — on a page cropped away from (0,0) every coordinate
 * must shift by the crop origin or the whole rebuild is offset by it.
 */
function pageOriginOffset(m: PdfiumModule, page: number): { dx: number; dy: number } {
  return withAlloc(m, 16, (ptr) => {
    // some producers write flipped boxes (top < bottom / left > right); PDFium
    // reports |height| but keeps object coordinates in the authored space, so
    // the origin is the MINIMUM corner, not the nominal left/bottom (P27)
    const read = (fn: (p: number, l: number, b: number, r: number, t: number) => number) =>
      fn(page, ptr, ptr + 4, ptr + 8, ptr + 12)
        ? {
            l: Math.min(m.HEAPF32[ptr >> 2]!, m.HEAPF32[(ptr >> 2) + 2]!),
            b: Math.min(m.HEAPF32[(ptr >> 2) + 1]!, m.HEAPF32[(ptr >> 2) + 3]!),
          }
        : null
    const box = read(m._FPDFPage_GetCropBox.bind(m)) ?? read(m._FPDFPage_GetMediaBox.bind(m))
    return box ? { dx: -box.l, dy: -box.b } : { dx: 0, dy: 0 }
  })
}

const shiftRect = (r: Rect, dx: number, dy: number): void => {
  r.x0 += dx
  r.x1 += dx
  r.y0 += dy
  r.y1 += dy
}

// ── AcroForm widget checkboxes (P29) ──
// Interactive checkbox/radio fields are ANNOTATIONS, not page content: the
// object walk never sees them and every form lost its boxes. Synthesize the
// same '☐' glyph chars the drawn-checkbox pass mints (checked state included)
// so they ride line grouping, cell routing, and the form-table detector.

/** widget squares outside this range are decoration or full-field outlines */
const WIDGET_BOX_MIN_PT = 4
/** per-page link annotation cap and URI byte cap (hostile files) */
const MAX_LINK_ANNOTS = 2000
const MAX_LINK_URI_BYTES = 8192
const WIDGET_BOX_MAX_PT = 24

/** UTF-16LE annotation string/name value ('' when absent or API missing) */
interface LinkAnnot {
  rect: Rect
  href: string
}

function readUriPath(m: PdfiumModule, doc: number, action: number): string {
  const len = m._FPDFAction_GetURIPath!(doc, action, 0, 0)
  if (len <= 1 || len > MAX_LINK_URI_BYTES) return ''
  return withAlloc(m, len, (buf) => {
    m._FPDFAction_GetURIPath!(doc, action, buf, len)
    return new TextDecoder().decode(m.HEAPU8.subarray(buf, buf + len - 1)).trim()
  })
}

/** link annotations in raw page space: URI actions and in-document GoTo destinations */
function readLinkAnnots(m: PdfiumModule, doc: number, page: number): LinkAnnot[] {
  if (
    typeof m._FPDFLink_Enumerate !== 'function' ||
    typeof m._FPDFLink_GetAnnotRect !== 'function' ||
    typeof m._FPDFLink_GetAction !== 'function' ||
    typeof m._FPDFLink_GetDest !== 'function' ||
    typeof m._FPDFAction_GetType !== 'function' ||
    typeof m._FPDFAction_GetDest !== 'function' ||
    typeof m._FPDFAction_GetURIPath !== 'function' ||
    typeof m._FPDFDest_GetDestPageIndex !== 'function'
  ) {
    return []
  }
  const out: LinkAnnot[] = []
  withAlloc(m, 8 + 4 * 4, (scratch) => {
    const posPtr = scratch
    const linkPtr = scratch + 4
    const rectPtr = scratch + 8
    m.HEAPU32[posPtr >> 2] = 0
    while (out.length < MAX_LINK_ANNOTS && m._FPDFLink_Enumerate!(page, posPtr, linkPtr)) {
      const link = m.HEAPU32[linkPtr >> 2]!
      if (!link || !m._FPDFLink_GetAnnotRect!(link, rectPtr)) continue
      const v = m.HEAPF32.subarray(rectPtr >> 2, (rectPtr >> 2) + 4)
      const rect: Rect = {
        x0: Math.min(v[0]!, v[2]!),
        x1: Math.max(v[0]!, v[2]!),
        y0: Math.min(v[1]!, v[3]!),
        y1: Math.max(v[1]!, v[3]!),
      }
      if (!(rect.x1 > rect.x0 && rect.y1 > rect.y0)) continue
      let href = ''
      const action = m._FPDFLink_GetAction!(link)
      let dest = 0
      if (action) {
        const type = m._FPDFAction_GetType!(action)
        if (type === PDFACTION_URI) href = readUriPath(m, doc, action)
        else if (type === PDFACTION_GOTO) dest = m._FPDFAction_GetDest!(doc, action)
      } else {
        dest = m._FPDFLink_GetDest!(doc, link)
      }
      if (!href && dest) {
        const pageIndex = m._FPDFDest_GetDestPageIndex!(doc, dest)
        if (pageIndex >= 0) href = `#${pageAnchorName(pageIndex)}`
      }
      if (href && (href.startsWith('#') || isSafeLinkUri(href))) out.push({ rect, href })
    }
  })
  return out
}

/** Word rejects control chars and unknown schemes in a relationship target */
function isSafeLinkUri(uri: string): boolean {
  return convert('extract.safe', uri)
}

function annotStringValue(m: PdfiumModule, annot: number, key: string): string {
  if (typeof m._FPDFAnnot_GetStringValue !== 'function') return ''
  return withAlloc(m, key.length + 1, (kb) => {
    for (let i = 0; i < key.length; i++) m.HEAPU8[kb + i] = key.charCodeAt(i)
    m.HEAPU8[kb + key.length] = 0
    const len = m._FPDFAnnot_GetStringValue!(annot, kb, 0, 0)
    if (len <= 2) return ''
    return withAlloc(m, len, (buf) => {
      m._FPDFAnnot_GetStringValue!(annot, kb, buf, len)
      return new TextDecoder('utf-16le').decode(m.HEAPU8.subarray(buf, buf + len - 2))
    })
  })
}

function textFieldChars(
  box: Rect,
  value: string,
  opts: { multiline: boolean; fontSize?: number },
): PdfChar[] {
  return convert('extract.field', box, value, opts.multiline, opts.fontSize ?? null)
}

/**
 * Text field /V through the form-fill layer: pdfium resolves it along the
 * /Parent chain (the standard layout keeps /V, /FT, /Ff, /DA on a parent
 * field whose /Kids are the widgets), same as IsChecked does for checkboxes.
 * Falls back to the widget dict's own /V when the field API is missing.
 */
function formFieldValue(m: PdfiumModule, form: number, annot: number): string {
  if (typeof m._FPDFAnnot_GetFormFieldValue === 'function') {
    const len = m._FPDFAnnot_GetFormFieldValue(form, annot, 0, 0)
    if (len > 2) {
      const v = withAlloc(m, len, (buf) => {
        m._FPDFAnnot_GetFormFieldValue!(form, annot, buf, len)
        return new TextDecoder('utf-16le').decode(m.HEAPU8.subarray(buf, buf + len - 2))
      })
      if (v !== '') return v
    }
  }
  return annotStringValue(m, annot, 'V')
}

function formFieldFontSize(m: PdfiumModule, form: number, annot: number): number {
  if (typeof m._FPDFAnnot_GetFontSize !== 'function') return 0
  return withAlloc(m, 4, (f) => {
    m.HEAPF32[f >> 2] = 0
    if (!m._FPDFAnnot_GetFontSize!(form, annot, f)) return 0
    const v = m.HEAPF32[f >> 2]!
    return Number.isFinite(v) && v > 0 ? v : 0
  })
}

interface WidgetChars {
  glyphs: PdfChar[]
  text: PdfChar[]
}

function readWidgetChars(m: PdfiumModule, doc: number, page: number): WidgetChars {
  if (
    typeof m._FPDFPage_GetAnnotCount !== 'function' ||
    typeof m._FPDFPage_GetAnnot !== 'function' ||
    typeof m._FPDFPage_CloseAnnot !== 'function' ||
    typeof m._FPDFAnnot_GetSubtype !== 'function' ||
    typeof m._FPDFAnnot_GetRect !== 'function' ||
    typeof m._FPDFAnnot_GetFormFieldType !== 'function' ||
    typeof m._FPDFAnnot_IsChecked !== 'function' ||
    typeof m._PDFiumExt_OpenFormFillInfo !== 'function' ||
    typeof m._PDFiumExt_InitFormFillEnvironment !== 'function' ||
    typeof m._PDFiumExt_ExitFormFillEnvironment !== 'function' ||
    typeof m._PDFiumExt_CloseFormFillInfo !== 'function'
  ) {
    return { glyphs: [], text: [] }
  }
  const total = m._FPDFPage_GetAnnotCount(page)
  if (total <= 0) return { glyphs: [], text: [] }
  const glyphs: PdfChar[] = []
  const text: PdfChar[] = []
  const formInfo = m._PDFiumExt_OpenFormFillInfo()
  if (!formInfo) return { glyphs: [], text: [] }
  let form = 0
  try {
    form = m._PDFiumExt_InitFormFillEnvironment(doc, formInfo)
    if (!form) return { glyphs: [], text: [] }
    // widget-level queries (font size from /DA) need the page bound to the
    // form environment; without it FPDFAnnot_GetFontSize reports failure
    if (typeof m._FORM_OnAfterLoadPage === 'function') m._FORM_OnAfterLoadPage(page, form)
    withAlloc(m, 4 * 4, (f4) => {
      for (let i = 0; i < total; i++) {
        const annot = m._FPDFPage_GetAnnot!(page, i)
        if (!annot) continue
        try {
          if (m._FPDFAnnot_GetSubtype!(annot) !== FPDF_ANNOT_WIDGET) continue
          const fieldType = m._FPDFAnnot_GetFormFieldType!(form, annot)
          const radio = fieldType === FPDF_FORMFIELD_RADIOBUTTON
          const isText = fieldType === FPDF_FORMFIELD_TEXT
          if (fieldType !== FPDF_FORMFIELD_CHECKBOX && !radio && !isText) continue
          if (!m._FPDFAnnot_GetRect!(annot, f4)) continue
          const v = m.HEAPF32.subarray(f4 >> 2, (f4 >> 2) + 4) // left top right bottom
          const box: Rect = {
            x0: Math.min(v[0]!, v[2]!),
            x1: Math.max(v[0]!, v[2]!),
            y0: Math.min(v[1]!, v[3]!),
            y1: Math.max(v[1]!, v[3]!),
          }
          if (isText) {
            // /Ff resolves along the /Parent chain like /V does
            const flags =
              typeof m._FPDFAnnot_GetFormFieldFlags === 'function'
                ? m._FPDFAnnot_GetFormFieldFlags(form, annot)
                : 0
            // a password field's value must never surface as plaintext
            if (flags & FPDF_FORMFLAG_TEXT_PASSWORD) continue
            text.push(
              ...textFieldChars(box, formFieldValue(m, form, annot), {
                multiline: (flags & FPDF_FORMFLAG_TEXT_MULTILINE) !== 0,
                fontSize: formFieldFontSize(m, form, annot),
              }),
            )
            continue
          }
          const side = Math.max(box.x1 - box.x0, box.y1 - box.y0)
          if (side < WIDGET_BOX_MIN_PT || side > WIDGET_BOX_MAX_PT) continue
          // IsChecked misses widgets whose value lives on the parent field
          // dict only — the appearance state name is the standard fallback
          // ('Off' = unchecked, any on-state name = checked)
          const appearanceState = annotStringValue(m, annot, 'AS')
          const checked =
            m._FPDFAnnot_IsChecked!(form, annot) === 1 ||
            (appearanceState !== '' && appearanceState !== 'Off')
          const code = radio ? (checked ? 0x25c9 : 0x25cb) : checked ? 0x2612 : 0x2610
          glyphs.push({
            code,
            text: String.fromCodePoint(code),
            box,
            looseBox: { ...box },
            originX: box.x0,
            originY: box.y0,
            angle: 0,
            fontSize: Math.min(Math.max(side, 6), 14),
            fontWeight: 400,
            fontFamily: 'Segoe UI Symbol',
            italic: false,
            color: '000000',
            isGenerated: true, // synthesized — not in the content stream
            isHyphen: false,
            script: scriptOf(code),
          })
        } finally {
          m._FPDFPage_CloseAnnot!(annot)
        }
      }
    })
  } finally {
    if (form && typeof m._FORM_OnBeforeClosePage === 'function') {
      m._FORM_OnBeforeClosePage(page, form)
    }
    if (form) m._PDFiumExt_ExitFormFillEnvironment(form)
    m._PDFiumExt_CloseFormFillInfo(formInfo)
  }
  return { glyphs, text }
}

// Map PDFium's unrotated user-space bounds to its rotated rendering surface.
function rotateToDisplay(r: Rect, rotation: number, width: number, height: number): void {
  let matrix: Matrix
  switch (rotation) {
    case 1:
      matrix = [0, -1, 1, 0, 0, height]
      break
    case 2:
      matrix = [-1, 0, 0, -1, width, height]
      break
    case 3:
      matrix = [0, 1, -1, 0, width, 0]
      break
    default:
      return
  }
  Object.assign(r, mapRectByMatrix(matrix, r))
}

/** Extract one page: chars + images + geometry + quality flags (+ fallback render). */
export function extractPage(
  m: PdfiumModule,
  doc: number,
  pageIndex: number,
  options: ExtractOptions = {},
): ExtractedPage {
  const page = m._FPDF_LoadPage(doc, pageIndex)
  if (!page) throw new Error(`could not load page ${pageIndex + 1}`)
  try {
    if (m._FPDFPage_CountObjects(page) > 500_000) throw new RangeError('PDF object limit exceeded')
    const widthPt = m._FPDF_GetPageWidthF(page)
    const heightPt = m._FPDF_GetPageHeightF(page)
    const rotation = m._FPDFPage_GetRotation(page)
    const pageRect: Rect = { x0: 0, y0: 0, x1: widthPt, y1: heightPt }

    const { dx, dy } = pageOriginOffset(m, page)
    const shifted = dx !== 0 || dy !== 0
    const frame = { width: widthPt, height: heightPt, rotation, dx, dy }
    const bgStack = detectBackgroundStack(m, doc, page, pageRect)
    const scans = bgStack.scans
    const textPage = m._FPDFText_LoadPage(page)
    let chars: PdfChar[] = []
    try {
      if (textPage) {
        chars = readModel<PdfChar[]>(
          'glyphs',
          readChars(m, textPage),
          readLinkAnnots(m, doc, page),
          frame,
        )
        // over a page-covering image (scan) the region renders find ink
        // everywhere — a guaranteed no-op that decodes the whole tile stack
        // into PDFium's page cache and exhausts the wasm heap (P29 B)
        if (scans === 0) {
          markInklessChars(m, page, chars)
        }
      }
    } finally {
      if (textPage) m._FPDFText_ClosePage(textPage)
    }

    const [prepared, ocrTextRecovered, ocrImageDominant, rawVisibleBody, hasRealText] = readModel<
      [PdfChar[], boolean, boolean, number, boolean]
    >('prepare', chars, readWidgetChars(m, doc, page), frame, scans)
    chars = prepared

    // P9 B: a page-covering background stack with raster members (gradient
    // shadings / wallpaper images) becomes one behindDoc bitmap. Text-less
    // pages stay out — the scanned/degraded fallback serves them better, and
    // excluding a scan's own image here would break scanned detection.
    let contentBox = bgStack.contentBox

    // P29 B: a graphics-dominant scan's tile stack must NOT bake — the bake
    // decodes every tile (heap death); the tiles embed raw via readImages
    let bgActive = hasRealText && bgStack.rasterIndices.length > 0 && !ocrImageDominant
    // suspect-only stacks (white-reporting fills that may be pattern washes):
    // probe the bake up front — a near-white result means a plain white page,
    // and activating the stack would drop its below-count vectors for nothing
    let probedBg: PageRender | null | undefined
    if (bgActive && bgStack.suspectOnly) {
      probedBg = renderPageBackground(m, doc, pageIndex, bgStack.count)
      if (probedBg === null) bgActive = false
    }

    // text buried under the background stack (template junk hidden by the
    // wallpaper/wash) is baked into the bgRender bitmap, occluded exactly as
    // authored — it must leave the char stream or it resurfaces (P16 B)
    if (bgActive && bgStack.count > 0) {
      const buried = buriedTextObjects(m, page, bgStack.count)
      for (const h of bgStack.formTextHandles) buried.add(h)
      if (buried.size > 0) {
        const textPage2 = m._FPDFText_LoadPage(page)
        try {
          if (textPage2) {
            chars = chars.filter(
              (c) =>
                c.pdfCharIndex === undefined ||
                !buried.has(m._FPDFText_GetTextObject(textPage2, c.pdfCharIndex)),
            )
          }
        } finally {
          if (textPage2) m._FPDFText_ClosePage(textPage2)
        }
      }
    }

    // searchable scans drop their page-covering tiles anyway — skip the
    // decodes up front: 90+ full-page tiles otherwise exhaust the wasm heap
    // (PDFium caches every decode) and later images vanish silently
    const pageAreaRaw = widthPt * heightPt
    const coversPage = (box: Rect): boolean =>
      pageAreaRaw > 0 &&
      intersectArea(box, { x0: 0, y0: 0, x1: widthPt, y1: heightPt }) / pageAreaRaw >=
        OCR_SCAN_IMAGE_COVER
    const ocrSkip = ocrTextRecovered ? coversPage : undefined
    const skipScanImagePayload =
      options.deferScannedRender === true && !hasRealText && !ocrTextRecovered && !bgActive
        ? (rawBox: Rect): boolean => {
            const b: Rect = { ...rawBox }
            if (shifted) shiftRect(b, dx, dy)
            rotateToDisplay(b, rotation, widthPt, heightPt)
            const displayArea = rectArea(pageRect)
            return displayArea > 0 && intersectArea(b, pageRect) / displayArea > SCANNED_IMAGE_COVER
          }
        : undefined
    let images = readImages(
      m,
      doc,
      page,
      bgActive ? bgStack.count : 0,
      ocrSkip,
      rotation,
      skipScanImagePayload,
    )
    const patternFills = readPatternFills(
      m,
      doc,
      pageIndex,
      bgStack.patterns,
      bgActive ? bgStack.count : 0,
    )
    if (patternFills.images.length > 0) {
      images = [...images, ...patternFills.images].sort((p, q) => (p.z ?? 0) - (q.z ?? 0))
    }
    // the consumed pattern paths stay in `paths` through vector-region
    // detection (a gradient blob is part of the illustration it sits in) and
    // leave the stream afterwards — the region bitmap or the pattern image
    // carries them
    const rawPaths = readPaths(m, page, bgActive ? bgStack.count : 0)
    type Model = {
      chars: PdfChar[]
      images: Array<{ source: number; box: Rect }>
      paths: Array<
        Omit<RawPath, 'subpaths'> & {
          subpaths: Array<Omit<RawSubpath, 'points'> & { points: Array<[number, number]> }>
        }
      >
      contentBox: Rect | null
    }
    type Quality = {
      degraded: boolean
      reason?: string
      scanned: boolean
      badUnicodeRatio: number
      quarterTurned: boolean
      rotatedDropped: number
    }
    const [normalized, quality] = readModel<[Model, Quality]>(
      'finish',
      {
        chars,
        images: images.map(({ box, synthetic }, source) => ({ box, synthetic, source })),
        paths: rawPaths,
        contentBox,
      },
      frame,
      options.cellData === true,
      ocrTextRecovered,
      ocrImageDominant,
    )
    chars = normalized.chars
    contentBox = normalized.contentBox
    images = normalized.images.map(({ box, source }) => ({ ...images[source]!, box }))
    const paths: RawPath[] = normalized.paths.map((path) => ({
      ...path,
      subpaths: path.subpaths.map((sub) => ({
        ...sub,
        points: sub.points.map(([x, y]) => ({ x, y })),
      })),
    }))
    const { rotatedDropped, quarterTurned } = quality
    const needsRender = quality.scanned || quality.degraded
    const deferRender = options.deferScannedRender === true && quality.scanned && !quality.degraded
    const render =
      needsRender && !deferRender
        ? (renderPagePng(m, page, options.renderScale ?? 2) ?? undefined)
        : undefined

    // cell-data mode never emits bitmaps, so producing bgRender would only
    // mute the content-lost guard below (a fully rotated page with a
    // background stack would ship with all body text removed)
    const bgRender =
      bgActive && !needsRender && !options.cellData
        ? (probedBg ?? renderPageBackground(m, doc, pageIndex, bgStack.count) ?? undefined)
        : undefined

    // P4: vector-illustration regions rasterize via PDFium; chars (axis
    // labels…), paths and images they cover leave the normal streams — the
    // bitmap already shows them
    let outChars = chars
    let outPaths = paths
    let outImages = images
    const vectorRegions: Rect[] = []
    if (!needsRender && (options.rasterizeVectorRegions ?? true)) {
      const centerIn = (r: Rect, region: Rect): boolean => {
        const cx = (r.x0 + r.x1) / 2
        const cy = (r.y0 + r.y1) / 2
        return cx >= region.x0 && cx <= region.x1 && cy >= region.y0 && cy <= region.y1
      }
      const regionImages: ExtractedImage[] = []
      for (const region of detectVectorRegions(paths, chars, pageRect)) {
        const art = renderPageRegionPng(m, page, region, options.renderScale ?? 2)
        if (!art) continue // rendering failed → leave the region's content in place
        vectorRegions.push(region)
        regionImages.push({
          box: region,
          data: art.data,
          mime: art.mime,
          pixelWidth: art.pixelWidth,
          pixelHeight: art.pixelHeight,
        })
      }
      if (vectorRegions.length > 0) {
        const covered = (r: Rect): boolean => vectorRegions.some((v) => centerIn(r, v))
        outChars = chars.filter((c) => !covered(c.box))
        outPaths = paths.filter(
          (p) =>
            !p.subpaths.every((sub) => {
              if (sub.points.length === 0) return true
              return covered(bboxOfPoints(sub.points))
            }),
        )
        outImages = [
          ...images.filter((img) => !vectorRegions.some((v) => overlapRatio(img.box, v) >= 0.8)),
          ...regionImages,
        ]
      }
    }

    if (patternFills.consumed.size > 0) {
      outPaths = outPaths.filter(
        (p) => p.fromForm || p.z === undefined || !patternFills.consumed.has(p.z),
      )
    }

    // P27 guard input: extraction kept NONE of the page's visible body text
    // and nothing visible (bake/region render) carries it either — the
    // pipeline degrades such a page instead of shipping it silently empty
    const textLost =
      !needsRender &&
      rawVisibleBody >= TEXT_LOST_MIN_CHARS &&
      !outChars.some((c) => !c.isGenerated && !c.invisible && !isWhitespaceCode(c.code)) &&
      vectorRegions.length === 0 &&
      bgRender === undefined

    const decorImages = needsRender
      ? []
      : readShadingDecor(
          m,
          doc,
          pageIndex,
          widthPt,
          heightPt,
          bgActive ? bgStack.count : 0,
          vectorRegions,
          rotation,
          dx,
          dy,
        )

    return {
      index: pageIndex,
      widthPt: quarterTurned ? heightPt : widthPt,
      heightPt: quarterTurned ? widthPt : heightPt,
      rotation,
      chars: outChars,
      images: outImages,
      paths: outPaths,
      degraded: quality.degraded,
      degradedReason: quality.reason,
      scanned: quality.scanned,
      hasStructTree: probeStructTree(m, page),
      render,
      vectorRegions,
      badUnicodeRatio: quality.badUnicodeRatio,
      ...(ocrTextRecovered ? { ocrTextRecovered } : {}),
      ...(ocrImageDominant ? { ocrImageKept: true } : {}),
      ...(textLost ? { textLost } : {}),
      ...(rotatedDropped > 0 ? { rotatedDropped } : {}),
      ...(options.cellData ? { cellData: true } : {}),
      ...(bgRender !== undefined ? { bgRender } : {}),
      ...(contentBox !== null ? { contentBox } : {}),
      ...(decorImages.length > 0 ? { decorImages } : {}),
    }
  } finally {
    m._FPDF_ClosePage(page)
  }
}
