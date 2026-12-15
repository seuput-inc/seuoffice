import { EngineError } from '@seuoffice/engine-wasm'
import { conversion } from '@seuoffice/engine-wasm/converters'

export const MAX_ODF_PART_BYTES = 64 * 1024 * 1024
type Code = 'unreadable' | 'not-a-text-document' | 'not-a-presentation' | 'limits_exceeded'

export class OdfConvertError extends Error {
  constructor(public readonly code: Code) {
    super(code)
    this.name = 'OdfConvertError'
  }
}
type Dropped = Array<{ what: string; count: number }>
export interface OdtToDocxResult {
  docx: Uint8Array
  blocks: number
  dropped: Dropped
}
export interface OdpToPptxResult {
  pptx: Uint8Array
  slides: number
  dropped: Dropped
}

function convert<T extends object>(kind: 'odt' | 'odp', bytes: Uint8Array) {
  try {
    return conversion<T>(kind, bytes)
  } catch (error) {
    if (error instanceof EngineError) {
      const { code } = error
      if (
        code === 'unreadable' ||
        code === 'not-a-text-document' ||
        code === 'not-a-presentation' ||
        code === 'limits_exceeded'
      )
        throw new OdfConvertError(code)
    }
    throw error
  }
}

export async function convertOdtToDocx(input: Uint8Array): Promise<OdtToDocxResult> {
  const { header, blobs } = convert<Omit<OdtToDocxResult, 'docx'>>('odt', input)
  return { ...header, docx: blobs[0]! }
}

export async function convertOdpToPptx(input: Uint8Array): Promise<OdpToPptxResult> {
  const { header, blobs } = convert<Omit<OdpToPptxResult, 'pptx'>>('odp', input)
  return { slides: header.slides, dropped: header.dropped, pptx: blobs[0]! }
}
