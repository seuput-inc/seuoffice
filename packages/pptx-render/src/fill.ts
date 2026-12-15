import { renderCall } from './wasm'
/**
 * 2.2 Fill / stroke resolution — converts pptx-engine Fill/Stroke (final values after
 * inheritance) into RenderFill/RenderStroke the render layer can consume directly
 * (px line width, angle in degrees, image dataUrl).
 */
import type { Fill, Stroke, ShadowEffect } from '@seuoffice/pptx-engine'
import type { RenderFill, RenderStroke, RenderShadow } from './render-tree'
import type { Viewport } from './coords'

/** Lookup function for image mediaRef → dataUrl (injected by the caller, may lazy-load). */
export type MediaResolver = (mediaRef: string) => string | undefined

/** Box a tile grid anchors to, in shape-local px (a table cell passes the whole table). */
export type TileFrame = { x: number; y: number; w: number; h: number }

export function resolveFill(
  fill: Fill | undefined,
  vp: Viewport,
  media?: MediaResolver,
  tileFrame?: TileFrame,
): RenderFill {
  return renderCall('resolveFill', [fill, vp, media, tileFrame], ['', '', 'media'])
}

export function resolveStroke(stroke: Stroke | undefined, vp: Viewport): RenderStroke | undefined {
  return renderCall('resolveStroke', [stroke, vp])
}

/** Outer shadow EMU/angle → px offsets (OOXML dir is clockwise, y-down, matching canvas). */
export function resolveGlow(
  glow: import('@seuoffice/pptx-engine').GlowEffect | undefined,
  vp: Viewport,
): import('./render-tree').RenderGlow | undefined {
  return renderCall('resolveGlow', [glow, vp])
}

export function resolveReflection(
  reflection: import('@seuoffice/pptx-engine').ReflectionEffect | undefined,
  vp: Viewport,
): import('./render-tree').RenderReflection | undefined {
  return renderCall('resolveReflection', [reflection, vp])
}

export function resolveShadow(
  shadow: ShadowEffect | undefined,
  vp: Viewport,
): RenderShadow | undefined {
  return renderCall('resolveShadow', [shadow, vp])
}
