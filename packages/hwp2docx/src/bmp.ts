import { invoke } from './package'

export function bmpToPng(bytes: Uint8Array): Uint8Array | null {
  const png = invoke('bitmap', bytes)
  return png.length ? png : null
}
