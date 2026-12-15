/**
 * Fonts for the translated text: finding an installed face that draws the
 * target language, measuring advances from its own tables, and subsetting
 * it for embedding.
 *
 * The installed-font lookup is the one the PDF editor's text editing uses
 * (@seuoffice/font-metrics, coverage gated by the editor's cmap reader).
 * Only TrueType (glyf) faces are taken: PDFium embeds them as FontFile2
 * as they are, while CFF faces need a FontFile3 relabel pass afterwards.
 */
import { fontCoversText } from '../../../../apps/pdf/src/main/font-cmap'
import { findFontCovering, findSystemFont, isTruetype } from '../../../font-metrics/src/font-locate'
import type { CompiledWasmModule, HbSubsetWasm } from './types'

// ── installed fonts ──

type Face = readonly [psName: string, family: string]

const LATIN_FACES: readonly Face[] = [
  ['ArialMT', 'Arial'],
  ['SegoeUI', 'Segoe UI'],
  ['Helvetica', 'Helvetica'],
  ['LiberationSans-Regular', 'Liberation Sans'],
  ['DejaVuSans', 'DejaVu Sans'],
]

/** regional faces first: Han characters are drawn differently per language */
const REGIONAL_FACES: Record<string, readonly Face[]> = {
  ko: [
    ['MalgunGothic', 'Malgun Gothic'],
    ['AppleSDGothicNeo-Regular', 'Apple SD Gothic Neo'],
    ['NanumGothic', 'NanumGothic'],
    ['NotoSansCJKkr-Regular', 'Noto Sans CJK KR'],
  ],
  ja: [
    ['YuGothic-Regular', 'Yu Gothic'],
    ['Meiryo', 'Meiryo'],
    ['MSGothic', 'MS Gothic'],
    ['HiraginoSans-W3', 'Hiragino Sans'],
    ['NotoSansCJKjp-Regular', 'Noto Sans CJK JP'],
  ],
  zh: [
    ['MicrosoftYaHei', 'Microsoft YaHei'],
    ['SimSun', 'SimSun'],
    ['PingFangSC-Regular', 'PingFang SC'],
    ['NotoSansCJKsc-Regular', 'Noto Sans CJK SC'],
  ],
  'zh-TW': [
    ['MicrosoftJhengHeiRegular', 'Microsoft JhengHei'],
    ['PMingLiU', 'PMingLiU'],
    ['PingFangTC-Regular', 'PingFang TC'],
    ['NotoSansCJKtc-Regular', 'Noto Sans CJK TC'],
  ],
  th: [
    ['LeelawadeeUI', 'Leelawadee UI'],
    ['Tahoma', 'Tahoma'],
    ['Thonburi', 'Thonburi'],
  ],
}

const usable = (bytes: Buffer | null, text: string): bytes is Buffer =>
  bytes !== null && isTruetype(bytes) && fontCoversText(bytes, text)

/**
 * An installed TrueType face that maps every char of `text`: the target
 * language's regional faces, then common Latin faces, then any installed face.
 */
export function defaultWritebackFontLocator(text: string, lang: string): Uint8Array | null {
  const regional = REGIONAL_FACES[lang] ?? REGIONAL_FACES[lang.split('-')[0]!] ?? []
  for (const [ps, family] of [...regional, ...LATIN_FACES]) {
    const bytes = findSystemFont(ps, family)
    if (usable(bytes, text)) return bytes
  }
  const any = findFontCovering(text)
  return usable(any, text) ? any : null
}

/** the locator's answer, checked: a TrueType face covering the text */
export function checkedFont(bytes: Uint8Array | null, text: string): Buffer | null {
  if (!bytes) return null
  const buf = Buffer.isBuffer(bytes)
    ? bytes
    : Buffer.from(bytes.buffer, bytes.byteOffset, bytes.length)
  return usable(buf, text) ? buf : null
}

// ── subsetting ──

/** the WebAssembly calls used here (this package compiles without the DOM typings) */
declare const WebAssembly: {
  compile(bytes: ArrayBuffer): Promise<CompiledWasmModule>
  instantiate(module: CompiledWasmModule): Promise<{ exports: unknown }>
}

/** hb-subset.wasm exports we call (numbers are pointers into its linear memory) */
interface HbSubset {
  memory: { buffer: ArrayBuffer }
  malloc(size: number): number
  free(ptr: number): void
  hb_blob_create(data: number, len: number, mode: number, userData: number, destroy: number): number
  hb_blob_destroy(blob: number): void
  hb_blob_get_data(blob: number, len: number): number
  hb_blob_get_length(blob: number): number
  hb_face_create(blob: number, index: number): number
  hb_face_destroy(face: number): void
  hb_face_reference_blob(face: number): number
  hb_set_add(set: number, value: number): void
  hb_set_clear(set: number): void
  hb_set_invert(set: number): void
  hb_subset_input_create_or_fail(): number
  hb_subset_input_destroy(input: number): void
  hb_subset_input_set(input: number, setType: number): number
  hb_subset_input_unicode_set(input: number): number
  hb_subset_or_fail(face: number, input: number): number
}

const HB_MEMORY_MODE_WRITABLE = 2
const HB_SUBSET_SETS_LAYOUT_FEATURE_TAG = 6

const MAX_SUBSETTERS = 8
let cachedInstances = 0
let instances = new WeakMap<object, Promise<HbSubset>>()

function loadHb(wasm: HbSubsetWasm): Promise<HbSubset> {
  let p = instances.get(wasm)
  if (!p) {
    p = (async () => {
      const module =
        wasm instanceof Uint8Array
          ? await WebAssembly.compile(Uint8Array.from(wasm).buffer)
          : wasm instanceof ArrayBuffer
            ? await WebAssembly.compile(wasm)
            : wasm
      const instance = await WebAssembly.instantiate(module)
      return instance.exports as unknown as HbSubset
    })()
    if (cachedInstances >= MAX_SUBSETTERS) {
      instances = new WeakMap()
      cachedInstances = 0
    }
    cachedInstances++
    instances.set(wasm, p)
  }
  return p
}

/**
 * A subsetter over the given wasm: the face cut down to the glyphs `text`
 * needs, layout features kept (same hb-subset calls as the PDF editor's
 * font-subset.ts, with the wasm handed in instead of resolved from disk).
 */
export async function createSubsetter(
  wasm: HbSubsetWasm,
): Promise<(font: Buffer, text: string) => Buffer> {
  const hb = await loadHb(wasm)
  return (font, text) => {
    const input = hb.hb_subset_input_create_or_fail()
    if (!input) throw new Error('hb_subset_input_create_or_fail failed')
    let fontPtr = 0
    let blob = 0
    let face = 0
    let subset = 0
    let result = 0
    try {
      fontPtr = hb.malloc(font.byteLength)
      if (!fontPtr) throw new Error('HarfBuzz font allocation failed')
      // views are re-taken after every alloc: malloc may grow (and detach) the memory
      new Uint8Array(hb.memory.buffer).set(font, fontPtr)
      blob = hb.hb_blob_create(fontPtr, font.byteLength, HB_MEMORY_MODE_WRITABLE, 0, 0)
      if (!blob) throw new Error('HarfBuzz blob creation failed')
      face = hb.hb_face_create(blob, 0)
      if (!face) throw new Error('HarfBuzz face creation failed')
      const features = hb.hb_subset_input_set(input, HB_SUBSET_SETS_LAYOUT_FEATURE_TAG)
      if (!features) throw new Error('HarfBuzz feature set failed')
      hb.hb_set_clear(features)
      hb.hb_set_invert(features)
      const unicodes = hb.hb_subset_input_unicode_set(input)
      if (!unicodes) throw new Error('HarfBuzz unicode set failed')
      for (const ch of text) hb.hb_set_add(unicodes, ch.codePointAt(0)!)
      subset = hb.hb_subset_or_fail(face, input)
      if (!subset) throw new Error('hb_subset_or_fail failed (corrupt font?)')
      result = hb.hb_face_reference_blob(subset)
      if (!result) throw new Error('HarfBuzz subset data unavailable')
      const len = hb.hb_blob_get_length(result)
      if (!len) throw new Error('hb-subset produced an empty font')
      const data = hb.hb_blob_get_data(result, 0)
      if (!data || data + len > hb.memory.buffer.byteLength)
        throw new Error('HarfBuzz subset outside memory')
      return Buffer.from(new Uint8Array(hb.memory.buffer, data, len))
    } finally {
      if (result) hb.hb_blob_destroy(result)
      if (subset) hb.hb_face_destroy(subset)
      if (face) hb.hb_face_destroy(face)
      if (blob) hb.hb_blob_destroy(blob)
      hb.hb_subset_input_destroy(input)
      if (fontPtr) hb.free(fontPtr)
    }
  }
}
