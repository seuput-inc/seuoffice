import { renderCall } from './wasm'

/**
 * Table cell <a:cell3D> bevel → flat shading bands (PowerPoint-measured, 96dpi probe deck).
 *
 * PowerPoint draws a bevelled cell as a darkened face (fill × 0.85) with four mitred bands
 * of the bevel width along the edges. With the default flood rig lit from the top the left
 * band is a specular highlight (≈ ×2.6, clamps to white), the top a mild highlight
 * (≈ ×1.35 at 40 % depth), the right a deep shadow (×0.40) and the bottom a mild one
 * (×0.89); the whole pattern rotates with the light-rig direction (dir="r" moves the
 * highlight to the top, the deep shadow to the bottom). Circle-type bevels hold the band
 * value for the outer 45 % and fade into the face; the "angle" preset stays flat.
 */

export type BevelEdge = 't' | 'r' | 'b' | 'l'

export interface CellBevelRender {
  /** Band width (px) along each edge */
  widthPx: number
  /** Gradient stops per edge; pos 0 = outer edge, 1 = inner edge */
  edges: Record<BevelEdge, Array<{ pos: number; color: string }>>
}

/** Darkened face color of a bevelled cell (#RRGGBB). */
export function bevelFaceColor(fill: string): string {
  return renderCall('bevelFaceColor', [fill])
}

export function buildCellBevel(
  fill: string,
  widthPx: number,
  preset: string | undefined,
  lightDir: string | undefined,
): CellBevelRender {
  return renderCall('buildCellBevel', [fill, widthPx, preset, lightDir])
}
