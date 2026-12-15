import { renderCall, fusedTrig } from './wasm'

export function isConnectorPreset(preset: string | undefined): boolean {
  return renderCall('isConnectorPreset', [preset])
}

export function connectorPoints(
  preset: string,
  w: number,
  h: number,
  flipH: boolean,
  flipV: boolean,
  adjust?: Record<string, number>,
): number[] {
  return renderCall('connectorPoints', [preset, w, h, flipH, flipV, adjust])
}

export function connectorBezier(pts: number[]): number[] {
  return renderCall('connectorBezier', [pts])
}

export function presetPolygon(
  preset: string | undefined,
  w: number,
  h: number,
  adjust?: Record<string, number>,
): number[] | null {
  return renderCall<number[] | null>('presetPolygon', [preset, w, h, adjust, fusedTrig]) ?? null
}

export function isPillPreset(preset: string | undefined): boolean {
  return renderCall('isPillPreset', [preset])
}

export interface PresetPathResult {
  /** Main path, fill + stroke */
  path?: string
  /** Fill-only subpath (OOXML path stroke="0", e.g. an arc's pie sector) */
  fillPath?: string
  /** Stroke-only subpath (OOXML path fill="none", e.g. arcs/brackets/decorative lines) */
  strokePath?: string
}

export function presetPath(
  preset: string | undefined,
  w: number,
  h: number,
  adjust?: Record<string, number>,
): PresetPathResult | null {
  return renderCall<PresetPathResult | null>('presetPath', [preset, w, h, adjust]) ?? null
}
