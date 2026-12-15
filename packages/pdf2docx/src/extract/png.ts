import { convert } from '../convert'
export function encodeRgbaPng(rgba: Uint8Array, width: number, height: number): Uint8Array {
  return convert('extract.png', rgba, width, height)
}
