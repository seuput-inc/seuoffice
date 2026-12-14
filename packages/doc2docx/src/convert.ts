import { EngineError, engineCall } from '@seuoffice/engine-wasm'
import { LEGACY_DOC_ERROR_CODES, LegacyDocError } from './errors'

/** Convert a binary Word file with the same engine used by the native shell. */
export async function convertLegacyDocToDocx(
  bytes: Uint8Array,
): Promise<{ docx: Uint8Array; warnings: string[] }> {
  // A mislabeled OOXML document is a pass-through. Preserve the caller's
  // buffer identity and avoid copying a potentially large ZIP across the ABI.
  if (
    bytes.length > 4 &&
    bytes[0] === 0x50 &&
    bytes[1] === 0x4b &&
    bytes[2] === 3 &&
    bytes[3] === 4
  )
    return { docx: bytes, warnings: ['the file is already Office Open XML; it was kept as is'] }
  try {
    const { header, blobs } = engineCall<{ warnings: string[] }>(
      { cmd: 'convertLegacyDoc', nowMs: Date.now() },
      [bytes],
    )
    return { docx: blobs[0]!, warnings: header.warnings }
  } catch (error) {
    if (error instanceof EngineError) {
      const code = LEGACY_DOC_ERROR_CODES.find((value) => value === error.code)
      if (code) throw new LegacyDocError(code, 'the binary document could not be read')
    }
    throw error
  }
}
