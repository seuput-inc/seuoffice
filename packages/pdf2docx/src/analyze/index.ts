import type { Rect } from '../geometry'
import type { ImageBlock, IrPage, CardRegion } from '../ir'
import { encodeRgbaPng } from '../extract/png'
import { analyze } from './engine'
export { analyzePage, type AnalyzeOptions } from './engine'
export { analyzeChars, dedupeDoubleDrawnChars, normalizeRegionalFontArtifacts } from './chars'
export { clusterCombiningMarks, groupIntoLines, type RawLine } from './lines'
export {
  groupIntoWords,
  isLetterSpacedLine,
  spaceGapThreshold,
  medianCharGap,
  type Word,
  type WordOptions,
} from './words'
export { buildSpans, isBoldChar } from './spans'
export { groupIntoBlocks, bodyContextOf, type BodyContext } from './blocks'
export {
  extractBackgroundPanels,
  extractFullBleedTiles,
  extractPageBackground,
  extractTextBackdrops,
  hexLuminance,
  isNearWhite,
  normalizeShapes,
  rectOfSubpath,
} from './shapes'
export {
  detectTables,
  detectCellVAlign,
  detectCellHAlign,
  groupStrokes,
  solveGrid,
  layoutCells,
  trimGhostEdgeColumns,
  type TableGrid,
  type CellLayout,
  type DetectedTables,
} from './table'
export { firstStrongDir, lineHasRtl, normalizeArabicForms, reorderVisualToLogical } from './rtl'
export {
  splitIntoUnits,
  clusterUnitRows,
  columnGapThreshold,
  type LineUnit,
  type UnitRow,
} from './units'
export { detectStreamTables, type DetectedStreamTables } from './stream'
export {
  detectSections,
  type SectionElement,
  type LayoutColumn,
  type LayoutSection,
} from './columns'
export { applySpacingChain } from './spacing'
export { classifyFloatImages, suppressTextShadowImages, type ClassifiedImages } from './floats'
export { applyTextShapeStyles, type StyledChars } from './styling'
export { detectFormTables, detectCheckboxSquares, type DetectedFormTables } from './form'
export { detectFootnotes, type DetectedFootnotes } from './footnotes'
export { extractEmptyFrames, type EmptyFrame } from './frames'
export { detectFurniture, type FurniturePage, type FurnitureResult } from './furniture'
export { applyDecorBorders, type DecorResult } from './decor'
export { detectListBlocks, parseListMarker, type ListSeq } from './lists'
export { detectTocBlocks, detectTocRows } from './toc'
export { detectVectorRegions } from './vector'
export { pageConfidence, PAGE_CONFIDENCE_MIN, type ConfidenceSignals } from './confidence'
export {
  classifyPage,
  classifyPages,
  computeCanvasPrior,
  isNewsletterStrongPage,
  isSlideProducer,
  isSlideSizedPage,
  type CanvasDocPrior,
  type DocMeta,
  type PageLayoutClass,
} from './canvas'

/** largest edge of an empty-frame bitmap: bounds the w*h*4 allocation */
export const FRAME_IMAGE_MAX_PX = 2048

/** hollow border bitmap for an empty stroke frame (P16 K) — alpha inside */
export function frameImage(box: Rect, color: string, widthPt: number): ImageBlock {
  const { image, pixels } = analyze<{ image: ImageBlock; pixels: Uint8Array }>(
    'frame',
    box,
    color,
    widthPt,
  )
  return {
    ...image,
    box,
    kind: 'image',
    data: encodeRgbaPng(pixels, image.pixelWidth, image.pixelHeight),
  }
}

/** one card candidate: the plate fill and its already-minted bgPanels image */
export interface CardCandidate {
  img: ImageBlock
  box: Rect
  color: string
  rounded: boolean
  z?: number
}

export function detectCardRegions(page: IrPage, candidates: readonly CardCandidate[]): void {
  const { ids, panels, cards } = analyze<{
    ids: (number | null)[]
    panels: (number | null)[]
    cards: CardRegion[]
  }>(
    'cards',
    { ...page, bgPanels: candidates.map((c) => ({ ...c.img, z: c.z })) },
    candidates.map(({ box, color, rounded }, panelIndex) => ({ panelIndex, box, color, rounded })),
  )
  if (cards.length) page.cards = cards
  ids.forEach((id, i) => {
    const b = page.blocks[i]!
    if (id !== null && b.kind === 'text') b.cardId = id
  })
  panels.forEach((id, i) => {
    if (id !== null) {
      candidates[i]!.img.cardId = id
      cards[id]!.box = candidates[i]!.box
    }
  })
}
