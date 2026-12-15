import { renderCall } from './wasm'

export function formatAutoNum(rawN: number, numType: string | undefined): string {
  return renderCall('formatAutoNum', [rawN, numType])
}
