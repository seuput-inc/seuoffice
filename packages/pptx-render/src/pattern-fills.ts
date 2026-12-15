import { renderCall } from './wasm'
export function patternGrid(preset: string): boolean[][] {
  return renderCall('patternGrid', [preset])
}
