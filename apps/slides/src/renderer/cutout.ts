/**
 * Core picture cutout (background removal) algorithm — delegates to `@seuoffice/ui`.
 */
import type { RGB } from '@seuoffice/ui'

export {
  removeBackground,
  sampleBackgroundColors,
  type CutoutResult,
  type PixelImage,
  type RGB,
} from '@seuoffice/ui'

/** Tolerance 0..100 -> per-channel RMS distance threshold (0..255). */
export function toleranceToThreshold(tolerance: number): number {
  return (Math.max(0, Math.min(100, tolerance)) * 255) / 100
}

/** Per-channel RMS color distance (0..255). */
export function colorDistance(a: RGB, b: RGB): number {
  const dr = a[0] - b[0]
  const dg = a[1] - b[1]
  const db = a[2] - b[2]
  return Math.sqrt((dr * dr + dg * dg + db * db) / 3)
}
