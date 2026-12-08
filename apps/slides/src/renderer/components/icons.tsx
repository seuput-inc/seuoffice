/** Ribbon and UI SVG icons for Slides; shared glyphs delegate to @seuoffice/ui. */
import { cloneElement, type ReactElement, type ReactNode, type SVGProps } from 'react'
import {
  RibbonIconSvg,
  IconFlipH as _IconFlipH,
  IconFlipV as _IconFlipV,
  IconBullets as _IconBullets,
  IconNumbered as _IconNumbered,
  IconIndentDec as _IconIndentDec,
  IconIndentInc as _IconIndentInc,
  IconAlignLeft as _IconAlignLeft,
  IconAlignCenter as _IconAlignCenter,
  IconAlignRight as _IconAlignRight,
  IconAlignJustify as _IconAlignJustify,
  IconLineSpacing as _IconLineSpacing,
  IconClearFormat as _IconClearFormat,
  IconPaste as _IconPaste,
  IconCut as _IconCut,
  IconCopy as _IconCopy,
  IconFormatPainter as _IconFormatPainter,
  IconTable as _IconTable,
  IconPicture as _IconPicture,
  IconShapes as _IconShapes,
  IconLink as _IconLink,
  IconComment as _IconComment,
  IconEquation as _IconEquation,
  IconSparkle as _IconSparkle,
  IconRemoveBg as _IconRemoveBg,
  IconZoomOut as _IconZoomOut,
  IconZoomIn as _IconZoomIn,
  IconZoom100 as _IconZoom100,
  IconOutlineView as _IconOutlineView,
  IconSidebarCollapse as _IconSidebarCollapse,
  IconNewChat as _IconNewChat,
  IconSave as _IconSave,
  IconUndo as _IconUndo,
  IconRedo as _IconRedo,
  IconPlus as _IconPlus,
  IconTrash as _IconTrash,
  IconPalette as _IconPalette,
  IconChart as _IconChart,
  IconRotateRight as _IconRotateRight,
  IconRotateLeft as _IconRotateLeft,
  IconReplacePicture as _IconReplacePicture,
  IconEye as _IconEye,
  IconEyeOff as _IconEyeOff,
} from '@seuoffice/ui'
import type { AnimEffectKind } from '../../shared/ipc'

interface IconProps {
  size?: number
}

function Svg({ size = 24, children }: IconProps & { children: ReactNode }) {
  return <RibbonIconSvg size={size}>{children}</RibbonIconSvg>
}

const s24 =
  (IconComp: (props: IconProps) => ReactNode) =>
  ({ size = 24 }: IconProps): ReactNode => <IconComp size={size} />

type Shape = string | ReactElement
const FILL = { fill: 'currentColor', stroke: 'none' } as const
const fr = (x: number, y: number, w: number, h: number, opacity?: number) =>
  r(x, y, w, h, undefined, opacity === undefined ? FILL : { ...FILL, opacity })
const fc = (cx: number, cy: number, rad: number) => c(cx, cy, rad, FILL)
const r = (
  x: number,
  y: number,
  width: number,
  height: number,
  rx?: number,
  props?: SVGProps<SVGRectElement>,
) => <rect x={x} y={y} width={width} height={height} rx={rx} {...props} />
const c = (cx: number, cy: number, rad: number, props?: SVGProps<SVGCircleElement>) => (
  <circle cx={cx} cy={cy} r={rad} {...props} />
)
const sp = (d: string, props: SVGProps<SVGPathElement>) => <path d={d} {...props} />
const t = (x: number, y: number, size: number, txt: string, bold?: boolean) => (
  <text
    x={x}
    y={y}
    fontSize={size}
    fill="currentColor"
    stroke="none"
    fontFamily="Segoe UI, sans-serif"
    fontWeight={bold ? 700 : 400}
  >
    {txt}
  </text>
)
const renderShape = (s: Shape, key: number): ReactElement =>
  typeof s === 'string' ? <path key={key} d={s} /> : cloneElement(s, { key })
const g =
  (...shapes: Shape[]) =>
  (props: IconProps): ReactElement => <Svg {...props}>{shapes.map(renderShape)}</Svg>
const ai =
  (...shapes: Shape[]) =>
  ({ size }: IconProps): ReactElement => (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      {shapes.map(renderShape)}
    </svg>
  )
const p = g

const IconBook = p(
  'M 12 6.13 C 10.43 4.95 7.82 4.43 4.82 4.69 v 13.57 c 3 -0.26 5.61 0.26 7.18 1.44 1.57 -1.17 4.18 -1.7 7.18 -1.44 V 4.69 c -3 -0.26 -5.61 0.26 -7.18 1.44 z M 12 6.13 v 13.57',
)

const ANIM_EFFECT_SHAPES: Record<AnimEffectKind, Shape[]> = {
  appear: [r(4, 5, 16, 14, 1.5, { strokeDasharray: '3 2.2' }), fr(8.2, 9.2, 7.6, 5.6)],
  fade: [fr(4.5, 6.5, 4.6, 11, 0.2), fr(9.7, 6.5, 4.6, 11, 0.5), fr(14.9, 6.5, 4.6, 11)],
  flyIn: [r(5.5, 3.5, 13, 8, 1), 'M12 21 V14.5 M8.8 17.4 L12 14.2 l3.2 3.2'],
  wipe: [r(3.5, 6, 17, 12, 1), fr(3.5, 6, 8.2, 12), 'M13.3 12 h4.8 M15.9 9.8 l2.2 2.2 -2.2 2.2'],
  wipeDown: [
    r(3.5, 4.5, 17, 15, 1),
    fr(3.5, 4.5, 17, 6.4),
    'M12 12.6 V17.3 M9.9 15.3 L12 17.4 l2.1 -2.1',
  ],
  splitIn: [
    r(3.5, 6, 17, 12, 1),
    'M5.8 12 h4.4 M8.3 9.9 l2.1 2.1 -2.1 2.1 M18.2 12 h-4.4 M15.7 9.9 l-2.1 2.1 2.1 2.1',
  ],
  bounce: ['M3.5 19.5 C6 7.5, 8.5 7.5, 11 19.5 C12.8 13, 14.6 13, 16.4 19.5', fc(19.3, 17.8, 1.9)],
  flipIn: [r(4, 6, 7, 12), 'M13.5 4.2 L20 6.4 V17.6 L13.5 19.8 Z'],
  zoom: [
    fr(9.2, 9.2, 5.6, 5.6),
    'M8 8 L4.5 4.5 M4.5 8 V4.5 H8 M16 16 L19.5 19.5 M19.5 16 V19.5 H16',
  ],
  pulse: [fc(12, 12, 2.2), c(12, 12, 5.6, { opacity: '0.65' }), c(12, 12, 9, { opacity: '0.35' })],
  spin: ['M12 5.4 A 6.6 6.6 0 1 1 5.4 12 M3.3 13.9 L5.4 11.5 7.7 13.8'],
  grow: [r(7.5, 7.5, 9, 9), 'M4.5 19.5 L19.5 4.5 M4.5 15.2 V19.5 H8.8 M19.5 8.8 V4.5 H15.2'],
  teeter: [
    r(5, 9.5, 14, 9, 1, { transform: 'rotate(-8 12 14)' }),
    'M6 6.6 A 7.5 4.5 0 0 1 18 6.6 M5.2 4.2 L6 6.8 8.6 6.1 M18.8 4.2 L18 6.8 15.4 6.1',
  ],
  disappear: [r(4, 5, 16, 14, 1.5, { strokeDasharray: '3 2.2' })],
  fadeOut: [fr(4.5, 6.5, 4.6, 11), fr(9.7, 6.5, 4.6, 11, 0.5), fr(14.9, 6.5, 4.6, 11, 0.2)],
  flyOut: [r(5.5, 3.5, 13, 8, 1), 'M12 14.2 V20.7 M8.8 17.5 L12 20.7 l3.2 -3.2'],
  wipeOut: [r(3.5, 6, 17, 12, 1), fr(12.3, 6, 8.2, 12), 'M10.7 12 H5.9 M8.1 9.8 L5.9 12 l2.2 2.2'],
  shrink: [
    r(9.6, 9.6, 4.8, 4.8, undefined, {
      fill: 'currentColor',
      stroke: 'none',
      transform: 'rotate(15 12 12)',
    }),
    'M4.5 4.5 L8.3 8.3 M8.3 5.1 V8.3 H5.1 M19.5 19.5 L15.7 15.7 M15.7 18.9 V15.7 H18.9',
  ],
  zoomOut: [
    r(3.5, 3.5, 17, 17, 1, { strokeDasharray: '2.6 2' }),
    'M5.6 5.6 L9.4 9.4 M9.4 6.2 V9.4 H6.2 M18.4 18.4 L14.6 14.6 M14.6 17.8 V14.6 H17.8',
  ],
  motionPath: [
    sp('M4.5 6 C10 3, 14 9, 18.6 15.8', { strokeDasharray: '3 2.2' }),
    'M18.9 10.9 l0.5 5.4 -5.4 -0.6',
  ],
  mediaPlay: [c(12, 12, 8.5), sp('M10 8.5 L15.5 12 L10 15.5 Z', FILL)],
  mediaPause: [c(12, 12, 8.5), sp('M9.6 8.5 V15.5 M14.4 8.5 V15.5', { strokeWidth: '2.2' })],
  mediaStop: [c(12, 12, 8.5), r(9, 9, 6, 6, 0.8, FILL)],
}

// ---- Shared suite icons (@seuoffice/ui) ----
export const IconBullets = s24(_IconBullets)
export const IconNumbered = s24(_IconNumbered)
export const IconIndentDec = s24(_IconIndentDec)
export const IconIndentInc = s24(_IconIndentInc)
export const IconAlignLeft = s24(_IconAlignLeft)
export const IconAlignCenter = s24(_IconAlignCenter)
export const IconAlignRight = s24(_IconAlignRight)
export const IconAlignJustify = s24(_IconAlignJustify)
export const IconLineSpacing = s24(_IconLineSpacing)
export const IconClearFormat = s24(_IconClearFormat)
export const IconPaste = s24(_IconPaste)
export const IconCut = s24(_IconCut)
export const IconCopy = s24(_IconCopy)
export const IconFormatPainter = s24(_IconFormatPainter)
export const IconTable = s24(_IconTable)
export const IconPicture = s24(_IconPicture)
export const IconShapes = s24(_IconShapes)
export const IconLink = s24(_IconLink)
export const IconComment = s24(_IconComment)
export const IconEquation = s24(_IconEquation)
export const IconSparkle = s24(_IconSparkle)
export const IconRemoveBg = s24(_IconRemoveBg)
export const IconZoomOut = s24(_IconZoomOut)
export const IconZoomIn = s24(_IconZoomIn)
export const IconZoom100 = s24(_IconZoom100)
export const IconOutlineView = s24(_IconOutlineView)
export const IconSidebarCollapse = s24(_IconSidebarCollapse)
export const IconNewChat = s24(_IconNewChat)
export const IconSave = s24(_IconSave)
export const IconUndo = s24(_IconUndo)
export const IconRedo = s24(_IconRedo)
export const IconPlus = s24(_IconPlus)
export const IconTrash = s24(_IconTrash)
export const IconPalette = s24(_IconPalette)
export const IconChart = s24(_IconChart)
export const IconRotateRight = s24(_IconRotateRight)
export const IconRotateLeft = s24(_IconRotateLeft)
export const IconReplacePicture = s24(_IconReplacePicture)
export const IconEye = s24(_IconEye)
export const IconEyeOff = s24(_IconEyeOff)

// ---- Slides-specific path icons ----
export const IconGrowFont = p(
  'M3.25 19 8.5 5.25 13.75 19M5.1 14.25h6.8 M18 17.5V6.75M14.9 9.85 18 6.75l3.1 3.1',
)
export const IconShrinkFont = p(
  'M3.25 19 8.5 5.25 13.75 19M5.1 14.25h6.8 M18 6.75V17.5M14.9 14.4l3.1 3.1 3.1-3.1',
)
export const IconSuperscript = p(
  'M4.05 9.9 12.45 19.5M12.45 9.9 4.05 19.5 M15.9 7.05a2.25 2.25 0 0 1 4.5 0c0 1.35-1.28 2.4-4.5 4.65h4.73',
)
export const IconSubscript = p(
  'M4.05 6.9 12.45 16.5M12.45 6.9 4.05 16.5 M15.9 14.85a2.25 2.25 0 0 1 4.5 0c0 1.35-1.28 2.4-4.5 4.65h4.73',
)
export const IconTextHighlight = p(
  'M4.5 16.5 14.25 6.75 a2.1 2.1 0 0 1 3 0 l0.75 0.75 a2.1 2.1 0 0 1 0 3 L8.25 20.25 H4.5 z',
)
export const IconCursor = p('M 5.97 4.52 18.03 12.8 l -5.12 1.21 L 10.49 19.43 5.97 4.52 Z')
export const IconPen = p(
  'm 3.78 20.22 1.17 -4.41 L 14.94 5.83 a 2.06 2.06 0 0 1 2.94 0 l 0.29 0.29 a 2.06 2.06 0 0 1 0 2.94 L 8.18 19.05 3.78 20.22 Z M 13.47 7.3 16.7 10.53',
)
export const IconEraser = p(
  'm12.495 5.29 6.765 6.765 a1.98 1.98 0 0 1 0 2.805 L14.64 19.48 H10.02 L4.74 14.2 a1.98 1.98 0 0 1 0 -2.805 l4.95 -4.95 a1.98 1.98 0 0 1 2.805 0 Z M7.875 8.92 15.63 16.675 M10.02 19.48 h10.56',
)
export const IconPlayFromStart = p(
  'M19.51 11.3 V6.57 a0.92 0.92 0 0 0 -0.92 -0.92 H5.41 a0.92 0.92 0 0 0 -0.92 0.92 v8.56 a0.92 0.92 0 0 0 0.92 0.92 h8.25 M10.85 14.2 l1.89 1.85 -1.89 1.85 M15.3 12.7 L20.9 16.05 L15.3 19.4 Z',
)
export const IconWordArt = p(
  'M 12 4.5 L 5.25 19.5 h 3.45 l 1.5 -3.75 h 3.6 l 1.5 3.75 h 3.45 L 12 4.5 Z M 8.4 13.8 h 7.2',
)
export const IconAudio = p(
  'M 5.15 9.76 h 2.99 L 12.62 5.78 v 12.45 L 8.14 14.24 H 5.15 z M 15.49 9.01 a 4.23 4.23 0 0 1 0 5.98 M 17.98 6.77 a 7.47 7.47 0 0 1 0 10.46',
)
export const Icon3d = p(
  'M 12 4.47 l 6.68 3.77 v 7.53 L 12 19.53 l -6.68 -3.77 V 8.23 z M 12 12 l 6.68 -3.77 M 12 12 L 5.32 8.23 M 12 12 v 7.53',
)
export const IconSwitchRowCol = p(
  'M 6.27 9.88 A 6.47 6.47 0 0 1 17.1 7.64 M 17.73 4.53 v 3.36 H 14.37 M 17.73 14.12 A 6.47 6.47 0 0 1 6.9 16.36 M 6.27 19.47 v -3.36 h 3.36',
)
export const IconTransMorph = p(
  'M4.75 9h11.5M13.5 6.25 16.25 9l-2.75 2.75 M19.25 15H7.75M10.5 17.75 7.75 15l2.75-2.75',
)
export const IconTransZoom = p(
  'M14 4.75h5.25V10M19 5 13.75 10.25 M10 19.25H4.75V14M5 19 10.25 13.75',
)
export const IconAnimStar = p(
  'm12 4.5 2.15 4.9 5.35.5-4 3.6 1.15 5.25L12 16l-4.65 2.75 1.15-5.25-4-3.6 5.35-.5Z',
)
export const IconPathRight = p('M4.75 12H18M14.75 8.75 18 12l-3.25 3.25')
export const IconPathDown = p('M12 4.75V18M8.75 14.75 12 18l3.25-3.25')
export const IconPathDiagonal = p('M5.5 5.5 18 18M18 13.4V18h-4.6')
export const IconPathZigzag = p('M4.75 15.5 8.75 9.5l3.75 5.5 4.25-6.25 M17.5 12.9V8.25h-4.6')
export const IconNoneX = p('m6.5 6.5 11 11M17.5 6.5l-11 11')
export const IconChangeCase = p(
  'M 3 18 L 7.5 6 L 12 18 M 4.7 13.5 h 5.6 M 20 12 v 6 M 20 14.2 a 2.7 2.7 0 1 0 0 1.6',
)

// ---- Slides-specific composite icons ----
export const IconFind = g(c(10.13, 10.13, 5.61), 'M 14.41 14.41 L 19.48 19.48')

export const IconDirLtr = g(
  'M 4.53 5.78 h 14.94 M 4.53 9.51 h 9.96 M 4.53 16.98 h 10.65',
  sp('M 14.7 14.1 l 4.35 2.88 -4.35 2.88 z', FILL),
)

export const IconDirRtl = g(
  'M 4.53 5.78 h 14.94 M 9.51 9.51 h 9.96 M 8.82 16.98 h 10.65',
  sp('M 9.3 14.1 l -4.35 2.88 4.35 2.88 z', FILL),
)

export const IconCharSpacing = g(
  t(4, 13.5, 13, 'AV'),
  'M4.5 18.75 h15 M7.2 16.05 4.5 18.75 l2.7 2.7 M16.8 16.05 19.5 18.75 l-2.7 2.7',
)

export const IconShapeStyle = g(
  r(4, 5, 11, 9, 1.5),
  r(9.5, 10.5, 10.5, 8.5, 1.5, { fill: 'var(--surface)' }),
)

export const IconFillColor = g(
  'M 7.6 10.4 12.6 5.4 l 5.6 5.6 -6.3 6.3 a 1.4 1.4 0 0 1 -2 0 L 5.6 13 a 1.4 1.4 0 0 1 0 -2 z M 12.6 5.4 10.9 3.7',
  sp('M 19.7 15.4 c 0.9 1.2 1.5 2.2 1.5 3 a 1.5 1.5 0 0 1 -3 0 c 0 -0.8 0.6 -1.8 1.5 -3 z', FILL),
)

export const IconSlideLayout = g(
  r(4.53, 5.15, 14.94, 13.69, 1),
  'M 7.64 8.89 h 8.72',
  r(7.64, 11.38, 3.74, 4.36, 0.5),
  r(12.62, 11.38, 3.74, 4.36, 0.5),
)

export const IconFooter = g(
  r(6.23, 4.49, 11.55, 15.02, 0.92),
  sp('M 7.96 14.54 h 8.09 M 7.96 16.62 h 8.09', { opacity: '0.9' }),
)

export const IconPageNumber = g(r(6.25, 4.5, 11.5, 15, 0.95), t(9.2, 15.5, 8, '#'))

export const IconSlideMaster = g(
  r(4.2, 4.8, 12, 8.4, 1.2),
  'M 6.6 7.8 h 7.2 M 6.6 10.2 h 4.8',
  r(9.6, 15, 9.6, 4.8, 0.96),
)

export const IconPageColor = g(
  'M 12.84 5.04 6.6 11.28 a 1.56 1.56 0 0 0 0 2.16 l 3.96 3.96 a 1.56 1.56 0 0 0 2.16 0 l 6.24 -6.24 z M 12.84 5.04 10.8 7.2',
  sp(
    'M 18.72 15.12 s 1.68 2.04 1.68 3.24 a 1.68 1.68 0 0 1 -3.36 0 c 0 -1.2 1.68 -3.24 1.68 -3.24 z',
    FILL,
  ),
)

export const IconPageBorders = g(r(4.53, 4.53, 14.94, 14.94, 1), r(7.52, 7.52, 8.96, 8.96))

export const IconPageSize = g(
  r(4.1, 6.25, 15.8, 11.5, 0.92),
  'M 8.8 8.8 L 15.2 15.2 M 11.4 8.8 h -2.6 v 2.6 M 12.6 15.2 h 2.6 v -2.6',
)

export const IconApplyAll = g(
  r(9.1, 5.25, 10.2, 7, 0.92),
  r(4.7, 9.15, 12.2, 9.6, 0.92, { fill: 'var(--surface, #fff)' }),
  'M 8 14.15 l 2.3 2.3 l 4.6 -4.6',
)

export const IconFitWindow = g(
  r(8.5, 8.5, 7, 7, 1.5),
  'M5.2 9.3 3.4 12l1.8 2.7 M18.8 9.3 20.6 12l-1.8 2.7 M9.3 5.2 12 3.4l2.7 1.8 M9.3 18.8 12 20.6l2.7-1.8',
)

export function IconReadMode(props: IconProps) {
  return <IconBook {...props} />
}

export const IconNavPane = g(
  r(4.49, 5.65, 15.02, 12.71, 0.92),
  'M 9.69 5.65 v 12.71 M 5.99 8.54 h 2.31 M 5.99 11.42 h 2.31 M 5.99 14.31 h 2.31',
)

export const IconPrintLayout = g(
  r(6.8, 4.49, 10.4, 15.02, 0.92),
  'M 9.11 7.96 h 5.78 M 9.11 10.85 h 5.78 M 9.11 13.73 h 5.78 M 9.11 16.62 h 3.47',
)

export const IconArrangeAll = g(r(4.49, 5.07, 15.02, 6.01, 0.92), r(4.49, 12.92, 15.02, 6.01, 0.92))

export const IconPosition = g(r(4.49, 4.49, 15.02, 15.02, 1.16), r(8.54, 8.54, 6.93, 6.93))

export function IconSidebarCollapseLeft({ size = 24 }: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.2"
      strokeLinecap="round"
      aria-hidden
    >
      <rect x="1.5" y="2.5" width="13" height="11" rx="1" />
      <path d="M5.5 2.5v11" />
      <path d="M12.5 8H8.1M9.8 5.9 7.7 8l2.1 2.1" strokeWidth="1.3" strokeLinejoin="round" />
    </svg>
  )
}

export const IconHighlighterPen = g(
  'M 8.85 13.89 15.53 7.21 a 1.64 1.64 0 0 1 2.39 0 l -1.13 -1.13 1.13 1.13 a 1.64 1.64 0 0 1 0 2.39 L 11.24 16.28 l -3.28 0.88 0.88 -3.28 Z',
  r(5.7, 18.05, 12.6, 3.02, 1.51, { fill: 'currentColor', stroke: 'none', opacity: '0.5' }),
)

export const IconPencilInk = g(
  'M6.3 17.7 4.5 19.5l1.8-4.95L15.75 5.1a1.95 1.95 0 0 1 2.85 0l.3.3a1.95 1.95 0 0 1 0 2.85L9.45 17.7H6.3Z M6.3 14.55h3.15v3.15 M14.1 6.75 17.25 9.9',
  sp('M4.8 21.3h4.5', { strokeDasharray: '1.2 1.5' }),
)

export const IconTextBox = g(
  r(4.49, 5.65, 15.02, 12.71, 1.16),
  'M 8.54 9.11 h 6.93 M 12 9.11 v 6.35',
)

export const IconNewSlide = g(
  r(4.53, 6.4, 14.94, 11.21, 0.62),
  'M 4.53 10.13 h 14.94 M 13.25 10.13 V 17.6',
)

export const IconSection = g(
  'M 4.53 5.78 h 14.94',
  sp('M 4.78 8.89 l 3.24 2.37 -3.24 2.37 z', FILL),
  r(10.13, 8.89, 9.34, 4.36, 0.62),
  r(10.13, 15.11, 9.34, 4.36, 0.62),
)

export const IconPlayCurrent = g(
  r(4.49, 5.65, 15.02, 10.4, 0.92),
  sp('M 10.27 8.3 v 5.08 l 4.39 -2.54 z', FILL),
  'M 12 16.04 v 2.31 M 9.11 18.35 h 5.78',
)

export const IconPlayBoxed = g(r(4.2, 4.2, 15.6, 15.6, 2), sp('M 9.9 8.3 v 7.4 l 6.2 -3.7 z', FILL))

export const IconNotes = g(r(4.2, 4.2, 15.6, 15.6, 2), 'M8 9.3h8M8 12.3h8M8 15.3h5')

export const IconPresenterView = g(
  r(4.49, 5.65, 10.4, 8.09, 0.92),
  r(12.58, 11.42, 6.93, 5.78, 0.92, { fill: 'var(--surface, #fff)' }),
  fc(16.04, 13.4, 1.15),
  sp('M 13.84 16.35 a 2.2 1.45 0 0 1 4.4 0 z', FILL),
)

export const IconCustomShow = g(
  r(4.49, 5.65, 15.02, 10.4, 0.92),
  'M 7.96 9.11 h 8.09 M 7.96 12 h 4.62 M 12 16.04 v 2.31 M 9.11 18.35 h 5.78',
)

export const IconSetupShow = g(
  r(4.49, 5.65, 15.02, 10.4, 0.92),
  'M 8.54 13.73 13.73 8.54 M 13.16 8.54 h 1.73 v 1.73 M 12 16.04 v 2.31 M 9.11 18.35 h 5.78',
)

export const IconHideSlide = g(r(5.65, 6.8, 12.71, 10.4, 0.92), 'M 4.49 19.51 19.51 4.49')

export const IconRehearse = g(
  c(12, 13.25, 6.23),
  'M 12 10.13 V 13.25 l 2.24 1.74 M 10.13 4.53 h 3.74 M 12 4.53 v 2.24',
)

export const IconRecord = g(c(12, 12, 7.48), fc(12, 12, 3.1))

export const IconSmartArt = g(
  r(9.11, 4.49, 5.78, 4.16, 0.92),
  r(4.49, 14.89, 5.78, 4.16, 0.92),
  r(13.73, 14.89, 5.78, 4.16, 0.92),
  'M 12 8.65 v 2.77 M 12 11.42 L 7.38 14.89 M 12 11.42 l 4.62 3.47',
)

export const IconIconLib = g(
  c(12, 12, 7.47),
  fc(9.26, 10.13, 0.87),
  fc(14.74, 10.13, 0.87),
  'M 8.64 13.99 a 4.23 4.23 0 0 0 6.72 0',
)

export const IconVideo = g(
  r(4.49, 6.8, 15.02, 10.4, 1.62),
  sp('M 10.5 9.69 l 3.93 2.31 -3.93 2.31 z', FILL),
)

export const IconScreenRec = g(
  r(4.49, 5.65, 15.02, 10.4, 1.39),
  'M 9.11 18.93 h 5.78',
  fc(12, 10.85, 2.31),
)

export const IconZoomJump = g(
  r(4.53, 4.53, 9.96, 7.47, 1),
  r(9.51, 12, 9.96, 7.47, 1),
  'M 14.49 8.27 l 3.74 0 M 18.22 8.27 l -1.74 -1.74 M 18.22 8.27 l -1.74 1.74',
)

export const IconDateTime = g(
  r(4.93, 6.3, 10.83, 10.83, 1.37),
  'M 4.93 9.72 h 10.83 M 8.01 4.93 V 7.44 M 13.14 4.93 V 7.44',
  c(16.56, 15.99, 3.42, { fill: 'var(--surface, #fff)' }),
  'M 16.56 14.28 v 1.71 l 1.25 1.03',
)

export const IconObjAlignLeft = g(
  'M 5.65 4.49 v 15.02',
  r(7.96, 6.23, 10.4, 4.16, 0.69),
  r(7.96, 13.62, 6.35, 4.16, 0.69),
)

export const IconObjAlignCenterH = g(
  'M 12 4.49 v 15.02',
  r(6.23, 6.23, 11.55, 4.16, 0.69),
  r(8.77, 13.62, 6.47, 4.16, 0.69),
)

export const IconObjAlignRight = g(
  'M 18.35 4.49 v 15.02',
  r(5.65, 6.23, 10.4, 4.16, 0.69),
  r(9.69, 13.62, 6.35, 4.16, 0.69),
)

export const IconObjAlignTop = g(
  'M 4.49 5.65 h 15.02',
  r(6.23, 7.96, 4.16, 10.4, 0.69),
  r(13.62, 7.96, 4.16, 6.35, 0.69),
)

export const IconObjAlignMiddle = g(
  r(6.23, 6.23, 4.16, 11.55, 0.69),
  r(13.62, 8.77, 4.16, 6.47, 0.69),
  'M 4.49 12 H 6.23 M 10.38 12 h 3.23 M 17.77 12 h 1.73',
)

export const IconObjAlignBottom = g(
  'M 4.49 18.35 h 15.02',
  r(6.23, 5.65, 4.16, 10.4, 0.69),
  r(13.62, 9.69, 4.16, 6.35, 0.69),
)

export const IconObjDistributeH = g(
  'M 5.65 4.49 v 15.02 M 18.35 4.49 v 15.02',
  r(9.92, 6.4, 4.16, 11.21, 0.69),
)

export const IconObjDistributeV = g(
  'M 4.49 5.65 h 15.02 M 4.49 18.35 h 15.02',
  r(6.4, 9.92, 11.21, 4.16, 0.69),
)

export const IconObjFlipH = s24(_IconFlipH)

export const IconObjFlipV = s24(_IconFlipV)

export const IconEditChartData = g(
  r(5.3, 5.3, 10.15, 10.15, 0.86),
  'M 5.3 8.65 h 10.15 M 8.65 5.3 v 10.15 M 17.62 13.19 l 1.84 1.84 -4.64 4.64 -2.48 0.65 0.65 -2.48 z',
)

export const IconChangeChartType = g(
  'M 6.79 8.8 A 5.81 5.81 0 0 1 16.74 6.9 M 17.45 4.3 v 3.08 H 14.37',
  fr(5.6, 13.9, 2.96, 5.45),
  fr(10.34, 11.29, 2.96, 8.06),
  fr(15.08, 12.59, 2.96, 6.75),
)

export function AnimEffectIcon({ kind, size }: { kind: AnimEffectKind; size?: number }) {
  return <Svg size={size}>{ANIM_EFFECT_SHAPES[kind].map(renderShape)}</Svg>
}

export const IconTransNone = g(r(4.75, 6, 14.5, 12, 1.5), 'M6.5 16.5 17.5 7.5')

export const IconTransFade = g(
  r(4.75, 4.75, 11, 9.5, 1.4, { strokeDasharray: '2.4 2.2' }),
  r(8.25, 9.75, 11, 9.5, 1.4),
)

export const IconTransPush = g(r(4.75, 6, 14.5, 12, 1.5), 'M12 15.5v-6M9.25 12.25 12 9.5l2.75 2.75')

export const IconTransWipe = g(r(4.75, 6, 14.5, 12, 1.5), 'M7.5 12h6M11.25 9.75 13.5 12l-2.25 2.25')

export const IconTransSplit = g(
  r(4.75, 6, 14.5, 12, 1.5),
  'M12 8.5v7 M9.5 12H7M8.25 10.75 7 12l1.25 1.25M14.5 12H17M15.75 10.75 17 12l-1.25 1.25',
)

export const IconTransCircle = g(c(12, 12, 7.25), c(12, 12, 3.25))

export const IconTransCover = g(
  'M14.5 8.25V6.25a1.5 1.5 0 0 0-1.5-1.5H6.25a1.5 1.5 0 0 0-1.5 1.5V13a1.5 1.5 0 0 0 1.5 1.5h2',
  r(9.75, 9.75, 9.5, 9.5, 1.5),
)

export const IconTransPull = g(
  r(4.75, 4.75, 9.5, 9.5, 1.5),
  'M9.5 15.75v2a1.5 1.5 0 0 0 1.5 1.5h6.75a1.5 1.5 0 0 0 1.5-1.5V11a1.5 1.5 0 0 0-1.5-1.5h-2',
)

export const IconTransDissolve = g(
  r(4.75, 6, 14.5, 12, 1.5),
  fc(9, 10, 0.8),
  fc(13.75, 9.25, 0.8),
  fc(15.75, 13.25, 0.8),
  fc(8.25, 14, 0.8),
  fc(12, 14.75, 0.8),
)

export const IconTransRandom = g(
  r(5, 5, 14, 14, 2.5),
  fc(9.25, 9.25, 1),
  fc(14.75, 9.25, 1),
  fc(12, 12, 1),
  fc(9.25, 14.75, 1),
  fc(14.75, 14.75, 1),
)

export const IconAnimNone = g(c(12, 12, 7.25), 'M6.9 17.1 17.1 6.9')

export const IconPathCircle = g(c(12, 12, 6.75), 'M15.5 3.9 12.7 5.2l1.3 2.75')

export const IconAiBeautify = ai(
  'M10.4948 15.0904C9.91037 14.5539 9.12711 14.5196 9.12711 14.5196C9.12711 14.5196 8.37299 14.4408 7.8691 14.7887C7.03613 15.3629 7.02071 16.5283 7.01385 16.7014C6.995 17.2293 7.03785 17.8652 6.71563 18.4239C6.24088 19.2466 5 19.5894 5 19.5894C5 19.5894 5.21081 19.8448 5.51246 19.9939C5.51246 19.9939 6.47226 20.5423 8.45012 20.0727C8.99 19.9442 9.58816 19.7796 10.0732 19.4763C10.6662 19.1061 11.105 18.5799 11.2232 18.3194C11.7374 17.2053 11.4752 15.9902 10.4948 15.0904Z M18.9872 4.57628C18.9772 4.39067 18.7726 4.29501 18.7726 4.29501C18.7726 4.29501 18.5538 4.25444 18.3736 4.34695C18.0654 4.50498 17.6181 4.70138 15.4274 7.19175C13.9033 8.92525 12.0146 11.2553 10.9207 12.5777C10.1021 13.5619 10.0281 14.2654 10.1806 14.6721C10.2108 14.7514 10.5825 15.0484 10.9207 15.2661C11.1663 15.4249 11.3406 15.5257 11.6199 15.5437C12.0717 15.5739 12.5127 15.2661 12.5127 15.2661C12.5127 15.2661 12.7483 15.0623 13.1086 14.587C13.8466 13.6144 15.1527 11.7581 16.2918 9.96583C17.7356 7.70256 18.8308 5.34067 18.8308 5.34067C18.8308 5.34067 19.0033 4.88149 18.9872 4.57628Z M7 4L7.22106 4.59745C7.51094 5.38087 7.65589 5.77259 7.94166 6.05833C8.22743 6.34409 8.61914 6.48903 9.40257 6.77893L10 7L9.40257 7.22107C8.61914 7.51097 8.22743 7.65592 7.94166 7.94167C7.65589 8.22741 7.51094 8.61913 7.22106 9.40255L7 10L6.77894 9.40255C6.48906 8.61913 6.34411 8.22741 6.05834 7.94167C5.77257 7.65592 5.38086 7.51097 4.59743 7.22107L4 7L4.59743 6.77893C5.38086 6.48903 5.77257 6.34409 6.05834 6.05833C6.34411 5.77259 6.48906 5.38087 6.77894 4.59745L7 4Z M18 16L18.1474 16.3983C18.3406 16.9206 18.4373 17.1817 18.6278 17.3722C18.8183 17.5627 19.0794 17.6594 19.6017 17.8526L20 18L19.6017 18.1474C19.0794 18.3406 18.8183 18.4373 18.6278 18.6278C18.4373 18.8183 18.3406 19.0794 18.1474 19.6017L18 20L17.8526 19.6017C17.6594 19.0794 17.5627 18.8183 17.3722 18.6278C17.1817 18.4373 16.9206 18.3406 16.3983 18.1474L16 18L16.3983 17.8526C16.9206 17.6594 17.1817 17.5627 17.3722 17.3722C17.5627 17.1817 17.6594 16.9206 17.8526 16.3983L18 16Z',
)

export const IconAiFactCheck = ai(
  c(11.9997, 12.0004, 9.53571),
  sp(
    'M18.2407 8.20112C18.5754 7.86675 19.118 7.86668 19.4526 8.20112C19.7873 8.53587 19.7873 9.07931 19.4526 9.41402L14.0727 14.7929C13.9119 14.9535 13.6936 15.044 13.4663 15.0439C13.2392 15.0437 13.0213 14.9535 12.8608 14.7929L11.3921 13.3222C11.1247 13.0544 11.0714 12.6529 11.2319 12.332L8.70555 14.8593C8.37087 15.194 7.82741 15.1939 7.49266 14.8593L4.53563 11.9023C4.20123 11.5676 4.20121 11.025 4.53563 10.6904C4.87039 10.3559 5.41388 10.3557 5.74852 10.6904L8.0991 13.041L12.8725 8.26753C13.2072 7.93333 13.7498 7.93331 14.0845 8.26753C14.4189 8.60218 14.4188 9.14572 14.0845 9.48042L11.6147 11.9492C11.936 11.7883 12.3371 11.8423 12.605 12.1103L13.4673 12.9736L18.2407 8.20112Z',
    FILL,
  ),
)

export const IconAiImage = ai(
  'M7.55042 9.62398C8.33741 9.62398 8.97538 8.986 8.97538 8.19902C8.97538 7.41203 8.33741 6.77405 7.55042 6.77405C6.76343 6.77405 6.12545 7.41203 6.12545 8.19902C6.12545 8.986 6.76343 9.62398 7.55042 9.62398Z M20.8474 11.05C20.8496 11.4966 20.8496 11.9708 20.8496 12.475C20.8496 16.7293 20.8496 18.8565 19.528 20.1782C18.2063 21.4998 16.0791 21.4998 11.8248 21.4998C7.57047 21.4998 5.44331 21.4998 4.12165 20.1782C2.8 18.8565 2.8 16.7293 2.8 12.475C2.8 8.22066 2.8 6.0935 4.12165 4.77184C5.44331 3.4502 7.57047 3.4502 11.8248 3.4502C12.3289 3.4502 12.8032 3.4502 13.2498 3.45239 M18.4756 2.49915L18.7206 3.16131C19.0419 4.02958 19.2026 4.46372 19.5193 4.78041C19.836 5.09712 20.2701 5.25776 21.1384 5.57905L21.8006 5.82407L21.1384 6.06909C20.2701 6.39038 19.836 6.55103 19.5193 6.86772C19.2026 7.18442 19.0419 7.61856 18.7206 8.48683L18.4756 9.14899L18.2306 8.48683C17.9093 7.61856 17.7487 7.18442 17.432 6.86772C17.1153 6.55103 16.6811 6.39038 15.8128 6.06909L15.1507 5.82407L15.8128 5.57905C16.6811 5.25776 17.1153 5.09712 17.432 4.78041C17.7487 4.46372 17.9093 4.02958 18.2306 3.16131L18.4756 2.49915Z M5.17599 21.0236C9.32974 16.06 13.9862 9.51375 20.8483 13.9391',
)

export const IconAnimPainter = g(
  r(8.4, 7.8, 2.4, 4.2, 1.2),
  r(3.6, 12, 12, 8.4, 1.2),
  'M 3.6 15.3 H 15.6 M 18.6 3 v 3.6 M 16.8 4.8 h 3.6 M 20.4 9.6 v 2.4 M 19.2 10.8 h 2.4',
)

export const IconSelectionPane = g(
  r(4.5, 4.5, 15, 15, 1.5),
  'M 7.5 8.5 h 9 M 7.5 12 h 9 M 7.5 15.5 h 6',
)

export const IconSameWidth = g(
  r(5, 4, 14, 5, 0.8),
  r(5, 11, 14, 5, 0.8),
  'M 5 20 h 14 M 7 18.5 L 5 20 L 7 21.5 M 17 18.5 L 19 20 L 17 21.5',
)

export const IconSameHeight = g(
  r(4, 5, 5, 14, 0.8),
  r(11, 5, 5, 14, 0.8),
  'M 20 5 v 14 M 18.5 7 L 20 5 L 21.5 7 M 18.5 17 L 20 19 L 21.5 17',
)

export const IconSameSize = g(r(3.5, 7, 7.5, 10, 0.8), r(13, 7, 7.5, 10, 0.8))

export const IconMergeShapes = g(c(9, 12, 5.5), c(15, 12, 5.5))
