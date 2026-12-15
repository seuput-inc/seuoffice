import { renderCall, fusedTrig } from './wasm'

export interface Scene3DProps {
  cameraPreset: string
  cameraRot?: { lat: number; lon: number; rev: number }
  lightRig?: string
  lightDir?: string
  lightRot?: { lat: number; lon: number; rev: number }
  extrusionEmu?: number
  zEmu?: number
  extrusionColor?: string
  material?: string
  bevelTop?: { wEmu: number; hEmu: number; preset: string }
}

export interface ExtrusionFaceRender {
  /** Projected face as an SVG path (local px relative to the shape box top-left; caps carry hole subpaths) */
  path: string
  /** Pre-shaded solid color ('#RRGGBB'), 'transparent' for wireframe edges */
  color: string
  /** Front cap: the adapter may substitute the shape's own (gradient/image) fill */
  front?: boolean
  stroke?: string
  strokeWidthPx?: number
}

export interface ExtrusionRender {
  /** Painter order: farthest first */
  faces: ExtrusionFaceRender[]
  /** legacyWireframe material: faces carry no fill, only edges */
  wireframe?: boolean
  /** Projected silhouette the shape's shadow/glow is cast from (front cap or bevel outline) */
  shadowPath?: string
  /** Straight-on bevel: the faces stay inside the flat outline, so flat-geometry effects still apply */
  flat?: boolean
}

export function extrusionFrontFace(faces: ExtrusionFaceRender[]): ExtrusionFaceRender | undefined {
  return renderCall('extrusionFrontFace', [faces])
}

export function flattenSvgPath(d: string, curveSegs = 10): number[][] {
  return renderCall('flattenSvgPath', [d, curveSegs])
}

export function ellipseRing(w: number, h: number, segs = 48): number[] {
  return renderCall('ellipseRing', [w, h, segs, fusedTrig])
}

export function roundRectRing(w: number, h: number, r: number, segsPerCorner = 6): number[] {
  return renderCall('roundRectRing', [w, h, r, segsPerCorner, fusedTrig])
}

export interface BuildExtrusionInput {
  /** Flattened closed outline rings (local px; holes as additional rings, even-odd) */
  rings: number[][]
  w: number
  h: number
  depthPx: number
  /** sp3d z: whole-shape shift toward the viewer (px) */
  zPx: number
  scene: Scene3DProps
  /** Resolved solid front color (callers reduce gradients to a mid color) */
  frontColor: string
  sideColor: string
  strokeColor?: string
  strokeWidthPx?: number
  /** Front cap keeps the shape's own non-solid fill (adapter substitutes it) */
  frontUsesFill?: boolean
}

export function inPlaneRotationDeg(scene: Scene3DProps): number | null {
  return renderCall<number | null>('inPlaneRotationDeg', [scene]) ?? null
}

export function flatCameraMirror(
  scene: Scene3DProps,
): { flipH: boolean; flipV: boolean; rotationDeg: number } | null {
  return (
    renderCall<{ flipH: boolean; flipV: boolean; rotationDeg: number } | null>('flatCameraMirror', [
      scene,
    ]) ?? null
  )
}

export function bevelMaterialFaceColor(fill: string, scene: Scene3DProps): string {
  return renderCall('bevelMaterialFaceColor', [fill, scene])
}

export interface BuildBevelInput {
  rings: number[][]
  w: number
  h: number
  scene: Scene3DProps
  /** Resolved solid front color (gradients reduced to a mid color) */
  frontColor: string
  /** Front cap keeps the shape's own non-solid fill */
  frontUsesFill?: boolean
  /** Bevel band width (px) */
  bevelPx: number
  strokeColor?: string
  strokeWidthPx?: number
}

export function buildBevelFaces(input: BuildBevelInput): ExtrusionRender | null {
  return renderCall<ExtrusionRender | null>('buildBevelFaces', [input]) ?? null
}

export function buildExtrusion(input: BuildExtrusionInput): ExtrusionRender | null {
  return renderCall<ExtrusionRender | null>('buildExtrusion', [input]) ?? null
}
