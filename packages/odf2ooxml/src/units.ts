import { conversion } from '@seuoffice/engine-wasm/converters'

export function odfLengthToEmu(value?: string): number | null {
  return conversion<{ length: number | null }>('odfLength', new TextEncoder().encode(value)).header
    .length
}
