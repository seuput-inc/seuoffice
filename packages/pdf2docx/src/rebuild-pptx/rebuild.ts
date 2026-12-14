import { engineInvoke } from '../../../engine-wasm/src/index'
import type { IrPage } from '../ir'

// Sections share the reading-order blocks. Send them only once and
// transfer the corresponding media buffers without JSON expansion.
export async function rebuildPptx(pages: IrPage[]): Promise<Uint8Array> {
  if (pages.length > 4096) throw new Error('PDF slide limit exceeded')
  let size = 0
  const media: Uint8Array[] = []
  const model = pages.map((page) => ({ ...page, sections: undefined }))
  const json = JSON.stringify(model, (_, value: unknown) => {
    if (value && typeof value === 'object' && 'data' in value && value.data instanceof Uint8Array) {
      size += value.data.byteLength
      if (size > 128 * 1024 * 1024) throw new Error('PDF images exceed limit')
      return { ...value, data: undefined, source: media.push(value.data) - 1 }
    }
    return value
  })
  return engineInvoke('pdfConvert.pptx', [json, ...media]) as Uint8Array
}
