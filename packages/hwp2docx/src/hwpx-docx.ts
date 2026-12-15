import { checkSize, HwpConvertError, invoke, isHwpBinary } from './package'

export { HwpConvertError }
export interface HwpxToDocxResult {
  docx: Uint8Array
  /** top-level blocks written (paragraphs + tables) */
  blocks: number
  /** constructs the filter could not represent, with how often each occurred */
  dropped: Array<{ what: string; count: number }>
  /** set when the source was an HWP binary read through rhwp */
  via?: 'rhwp'
}

export async function convertHwpxToDocx(hwpx: Uint8Array): Promise<HwpxToDocxResult> {
  checkSize(hwpx)
  if (isHwpBinary(hwpx)) throw new HwpConvertError('hwp-binary')
  const reply = invoke('import', hwpx)
  const end = reply.indexOf(10)
  if (end < 0) throw new HwpConvertError('unreadable')
  const meta = JSON.parse(new TextDecoder().decode(reply.subarray(0, end))) as Omit<
    HwpxToDocxResult,
    'docx'
  >
  return { ...meta, docx: reply.subarray(end + 1) }
}
