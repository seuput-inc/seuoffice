import type { Rect } from '../geometry'
import type { LineUnit } from './passes'
import { analyze, unitRef } from './engine'
import type { ImageBlock } from '../ir'

export interface ClassifiedImages {
  /** float field set; excluded from column detection and the flow chain */
  floats: ImageBlock[]
  inline: ImageBlock[]
}
type Ref = ImageBlock & { source: number }
const imageRef = (image: ImageBlock, source: number): Ref => ({ ...image, source })

export function suppressTextShadowImages(
  images: readonly ImageBlock[],
  units: readonly LineUnit[],
): ImageBlock[] {
  return analyze<Ref[]>('shadow', images.map(imageRef), units.map(unitRef)).map(
    (ref) => images[ref.source]!,
  )
}

export function classifyFloatImages(
  images: readonly ImageBlock[],
  allUnits: readonly LineUnit[],
  /** page area (pt²) — enables the corner-badge rule (P9 C) when provided */
  pageAreaPt2?: number,
  /** page rect — enables the wallpaper page-cover rule (P11 A) when provided */
  pageBox?: Rect,
): ClassifiedImages {
  const [floats, inline] = analyze<[Ref[], Ref[]]>(
    'floats',
    images.map(imageRef),
    allUnits.map(unitRef),
    pageAreaPt2 ?? null,
    pageBox ?? null,
  )
  for (const f of floats) images[f.source]!.float = f.float
  return {
    floats: floats.map((f) => images[f.source]!),
    inline: inline.map((f) => images[f.source]!),
  }
}
