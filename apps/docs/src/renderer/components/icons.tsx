/** Small monochrome SVG icons approximating Word's ribbon glyphs. */

import type { ReactNode } from 'react'
import { RibbonIconSvg as Svg, type IconProps } from '@seuoffice/ui'

export {
  IconAlert,
  IconAlignCenter,
  IconAlignJustify,
  IconAlignLeft,
  IconAlignRight,
  IconBullets,
  IconCaret,
  IconChart,
  IconCheck,
  IconChevronLeft,
  IconChevronRight,
  IconClearFormat,
  IconClock,
  IconClose,
  IconComment,
  IconCopy,
  IconCrop,
  IconCut,
  IconEquation,
  IconEye,
  IconEyeOff,
  IconFlipH,
  IconFlipV,
  IconFormatPainter,
  IconGear,
  IconIndentDec,
  IconIndentInc,
  IconLineSpacing,
  IconLink,
  IconLock,
  IconMoon,
  IconNewChat,
  IconNumbered,
  IconOutlineView,
  IconPalette,
  IconPaste,
  IconPencil,
  IconPicture,
  IconPilcrow,
  IconPlus,
  IconRedo,
  IconRemoveBg,
  IconReplacePicture,
  IconRotateLeft,
  IconRotateRight,
  IconSave,
  IconSearch,
  IconSend,
  IconShapes,
  IconSidebarCollapse,
  IconSparkle,
  IconSpellcheck,
  IconStop,
  IconTable,
  IconTheme,
  IconTrash,
  IconUndo,
  IconWand,
  IconZoom100,
  IconZoomIn,
  IconZoomOut,
} from '@seuoffice/ui'

function LetterA({ dx = 0 }: { dx?: number }) {
  return <path d={`M${2.43 + dx} 12.5 ${5.67 + dx} 4l3.25 8.5M${3.55 + dx} 9.56h4.24`} />
}

const PAGE = <path d="M4.92 3h4.62l1.93 1.93v8.09h-6.55z" />

function TextGlyph({
  x,
  y,
  s,
  children,
  bold,
}: {
  x: number
  y: number
  s: number
  children: string
  bold?: boolean
}) {
  return (
    <text
      x={x}
      y={y}
      fontSize={s}
      fill="currentColor"
      stroke="none"
      fontFamily="Segoe UI, sans-serif"
      fontWeight={bold ? 700 : 400}
    >
      {children}
    </text>
  )
}

const PASTE_BOARD = (
  <>
    <path d="M 5.43 12.11 H 3.93 C 3.23 12.11 2.67 11.54 2.67 10.84 V 4.53 C 2.67 3.83 3.23 3.26 3.93 3.26 H 4.88 M 11.51 5.16 V 4.53 C 11.51 3.83 10.94 3.26 10.25 3.26 H 9.3" />
    <rect x="5.19" y="2" width="3.79" height="1.89" rx="0.63" />
    <path d="M 12.14 5.16 H 6.46 C 5.76 5.16 5.19 5.72 5.19 6.42 V 12.74 C 5.19 13.43 5.76 14 6.46 14 H 12.14 C 12.84 14 13.4 13.43 13.4 12.74 V 6.42 C 13.4 5.72 12.84 5.16 12.14 5.16 Z" />
  </>
)

function IconBorderDashedFrame() {
  return (
    <rect
      x="3.02"
      y="3.02"
      width="9.96"
      height="9.96"
      rx="0.42"
      strokeWidth="1"
      strokeDasharray="1.5 1.7"
      opacity="0.55"
    />
  )
}

function Magnifier({ children }: { children?: ReactNode }) {
  return (
    <>
      <circle cx="7.15" cy="7.15" r="4.08" />
      <path d="M 10.21 10.21 13.1 13.1" strokeWidth="1" />
      {children}
    </>
  )
}

function pathIcon(d: string, paint?: number) {
  return (props: IconProps) => (
    <Svg {...props} paint={paint}>
      <path d={d} />
    </Svg>
  )
}

export function IconMultilevel(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.61" y="3.62" width="1.39" height="1.39" fill="currentColor" stroke="none" />
      <path d="M 5.69 4.31 h 6.93" />
      <rect x="4.54" y="7.52" width="1.39" height="1.39" fill="currentColor" stroke="none" />
      <path d="M 7.62 8.21 h 5.01" />
      <rect x="6.46" y="11.42" width="1.39" height="1.39" fill="currentColor" stroke="none" />
      <path d="M 9.54 12.11 h 3.08" />
    </Svg>
  )
}

export function IconDirLtr(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 3.02 3.85 h 9.96 M 3.02 6.34 h 6.64 M 3.02 11.32 h 7.1" />
      <path d="M 9.8 9.4 l 2.9 1.92 -2.9 1.92 z" fill="currentColor" stroke="none" />
    </Svg>
  )
}

export function IconDirRtl(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 3.02 3.85 h 9.96 M 6.34 6.34 h 6.64 M 5.88 11.32 h 7.1" />
      <path d="M 6.2 9.4 l -2.9 1.92 2.9 1.92 z" fill="currentColor" stroke="none" />
    </Svg>
  )
}

export function IconGrowFont(props: IconProps) {
  return (
    <Svg {...props} paint={1.4}>
      <LetterA />
      <path d="M12 12.1V4.6M9.93 6.67 12 4.6l2.07 2.07" />
    </Svg>
  )
}

export function IconShrinkFont(props: IconProps) {
  return (
    <Svg {...props} paint={1.4}>
      <LetterA />
      <path d="M12 4.6v7.5M9.93 10.03 12 12.1l2.07-2.07" />
    </Svg>
  )
}

export function IconChangeCase(props: IconProps) {
  return (
    <Svg {...props} paint={1.4}>
      <LetterA dx={-0.9} />
      <circle cx="11.3" cy="10.55" r="1.95" fill="none" />
      <path d="M13.25 8.15v4.35" />
    </Svg>
  )
}

export function IconFontColorA(props: IconProps) {
  return (
    <Svg {...props} paint={1.4}>
      <LetterA dx={2.33} />
    </Svg>
  )
}

export const IconFontDialog = pathIcon(
  'M 2.6 4.3 h 7.4 M 2.6 7.9 h 5.6 M 2.6 11.5 h 3.8 M 9.8 9.9 h 4.4 v 4.4 M 14.2 9.9 L 9.9 14.2',
  1.4,
)

export const IconSuperscript = pathIcon(
  'M2.7 6.6 8.3 13M8.3 6.6 2.7 13 M10.6 4.7a1.5 1.5 0 0 1 3 0c0 .9-.85 1.6-3 3.1h3.15',
  1.4,
)

export const IconSubscript = pathIcon(
  'M2.7 4.6 8.3 11M8.3 4.6 2.7 11 M10.6 9.9a1.5 1.5 0 0 1 3 0c0 .9-.85 1.6-3 3.1h3.15',
  1.4,
)

export function IconHighlight(props: IconProps) {
  return (
    <Svg {...props} paint={1.4}>
      <path d="M3 10.5 9.5 4a1.4 1.4 0 0 1 2 0l0.5 0.5a1.4 1.4 0 0 1 0 2L5.5 13H3z" fill="none" />
      <path d="M2.2 13h4" />
    </Svg>
  )
}

export function IconPasteSource(props: IconProps) {
  return (
    <Svg {...props}>
      {PASTE_BOARD}
      <path d="M 11.6 6.9 L 8.6 9.9 M 8.6 9.9 C 7.6 9.9 7.1 10.6 7.1 11.7 C 7.9 11.9 9 11.6 9.2 10.5" />
    </Svg>
  )
}

export function IconPasteMerge(props: IconProps) {
  return (
    <Svg {...props}>
      {PASTE_BOARD}
      <path d="M 7 7.2 L 9.3 9.5 L 7 11.8 M 11.6 7.2 L 9.3 9.5 L 11.6 11.8" />
    </Svg>
  )
}

export function IconPasteText(props: IconProps) {
  return (
    <Svg {...props}>
      {PASTE_BOARD}
      <path d="M 7.2 12 L 9.3 7 L 11.4 12 M 7.9 10.4 H 10.7" />
    </Svg>
  )
}

export const IconCommentPrev = pathIcon(
  'M 2.99 3.91 h 10.01 v 6.83 h -5.46 L 4.81 13.46 v -2.73 h -1.82 z M 9 5.5 L 7 7.33 L 9 9.15',
)

export const IconCommentNext = pathIcon(
  'M 2.99 3.91 h 10.01 v 6.83 h -5.46 L 4.81 13.46 v -2.73 h -1.82 z M 7 5.5 L 9 7.33 L 7 9.15',
)

export const IconComments = pathIcon(
  'M 5.75 3.45 h 7.28 v 5.46 h -1.68 M 2.99 5.75 h 8.19 v 5.46 h -4.1 L 4.81 13.5 v -2.29 h -1.82 z M 5.27 8.2 h 3.9',
)

export function IconPageBreak(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 4.92 3 h 6.16 v 3.47 M 4.92 3 v 3.47 M 4.92 13.01 h 6.16 v -3.46 M 4.92 13.01 v -3.46" />
      <path
        d="M 3 8 h 1.54 M 5.69 8 h 1.54 M 8.39 8 h 1.54 M 11.08 8 h 1.93"
        strokeDasharray="none"
      />
    </Svg>
  )
}

export function IconHeader(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="4.15" y="3" width="7.7" height="10.01" rx="0.62" />
      <path d="M 5.31 4.92 h 5.39 M 5.31 6.31 h 5.39" strokeWidth="1" opacity="0.9" />
    </Svg>
  )
}

export function IconFooter(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="4.15" y="3" width="7.7" height="10.01" rx="0.62" />
      <path d="M 5.31 9.69 h 5.39 M 5.31 11.08 h 5.39" strokeWidth="1" opacity="0.9" />
    </Svg>
  )
}

export function IconPageNumber(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="4.15" y="3" width="7.7" height="10.01" rx="0.62" />
      <TextGlyph x={6.15} y={10.31} s={5.39}>
        #
      </TextGlyph>
    </Svg>
  )
}

export function IconSymbol(props: IconProps) {
  return (
    <Svg {...props}>
      <TextGlyph x={3.2} y={13} s={13}>
        Ω
      </TextGlyph>
    </Svg>
  )
}

export function IconTableDelete(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.26" y="3.62" width="8.03" height="7.3" rx="0.58" />
      <path
        d="M 3.26 6.03 h 8.03 M 3.26 8.51 h 8.03 M 5.96 3.62 v 7.3 M 8.58 3.62 v 7.3"
        strokeWidth="1"
      />
      <path d="M 9.17 9.17 h 4.09 v 4.09 H 9.17 z" fill="var(--surface, #fff)" stroke="none" />
      <path d="m 9.97 9.97 2.63 2.63 M 12.6 9.97 l -2.63 2.63" strokeWidth="1" />
    </Svg>
  )
}

export function IconAutoFit(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.1" y="4" width="9.8" height="8" rx="0.65" />
      <path d="M 6.35 4 v 8 M 9.65 4 v 8 M 3.1 8 h 9.8" strokeWidth="1" />
      <path d="M 1.35 8 h 2.6 M 1.35 8 l 1 -1 M 1.35 8 l 1 1" />
      <path d="M 14.65 8 h -2.6 M 14.65 8 l -1 -1 M 14.65 8 l -1 1" />
    </Svg>
  )
}

export function IconRepeatHeader(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="3.45" width="8.8" height="9.1" rx="0.65" />
      <path d="M 3 6.2 h 8.8 M 3 9.35 h 8.8 M 7.4 3.45 v 9.1" strokeWidth="1" />
      <path d="M 3.6 4.8 h 7.6" strokeWidth="1.5" />
      <path d="M 11.35 10.15 a 2.15 2.15 0 1 1 -0.5 2.25" />
      <path d="m 10.2 10.15 1.3 -0.05 -0.35 1.22" />
    </Svg>
  )
}

export function IconTableProperties(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.85" y="3.2" width="7.7" height="9.6" rx="0.65" />
      <path d="M 2.85 6.4 h 7.7 M 2.85 9.6 h 7.7 M 6.7 3.2 v 9.6" strokeWidth="1" />
      <path d="M 11.7 5.15 h 2.15 M 11.7 8 h 2.15 M 11.7 10.85 h 2.15" />
      <circle cx="12.35" cy="5.15" r="0.55" fill="currentColor" stroke="none" />
      <circle cx="13.15" cy="8" r="0.55" fill="currentColor" stroke="none" />
      <circle cx="12.65" cy="10.85" r="0.55" fill="currentColor" stroke="none" />
    </Svg>
  )
}

export function IconRowInsertAbove(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 8 6.18 V 2.98 M 6.63 4.35 8 2.98 l 1.37 1.37" />
      <rect x="3.44" y="7.62" width="9.12" height="5.32" rx="0.61" />
      <path d="M 3.44 10.28 h 9.12 M 8 7.62 v 5.32" strokeWidth="1" />
    </Svg>
  )
}

export function IconRowInsertBelow(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.44" y="3.06" width="9.12" height="5.32" rx="0.61" />
      <path d="M 3.44 5.72 h 9.12 M 8 3.06 v 5.32" strokeWidth="1" />
      <path d="M 8 9.82 v 3.19 M 6.63 11.65 8 13.02 l 1.37 -1.37" />
    </Svg>
  )
}

export function IconColInsertLeft(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 6.18 8 H 2.98 M 4.35 6.63 2.98 8 l 1.37 1.37" />
      <rect x="7.62" y="3.44" width="5.32" height="9.12" rx="0.61" />
      <path d="M 10.28 3.44 v 9.12 M 7.62 8 h 5.32" strokeWidth="1" />
    </Svg>
  )
}

export function IconColInsertRight(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.06" y="3.44" width="5.32" height="9.12" rx="0.61" />
      <path d="M 5.72 3.44 v 9.12 M 3.06 8 h 5.32" strokeWidth="1" />
      <path d="M 9.82 8 h 3.19 M 11.65 6.63 13.02 8 l -1.37 1.37" />
    </Svg>
  )
}

export function IconMergeCells(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="4.15" width="10.01" height="7.7" rx="0.62" />
      <path d="M 8 4.15 v 1.54 M 8 10.31 v 1.54" strokeWidth="1" />
      <path d="M 4.46 8 h 2.31 M 5.77 7 6.77 8 5.77 9" />
      <path d="M 11.54 8 h -2.31 M 10.23 7 9.23 8 l 1 1" />
    </Svg>
  )
}

export function IconSplitCells(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="4.15" width="10.01" height="7.7" rx="0.62" />
      <path d="M 8 4.15 v 7.7" strokeWidth="1" />
      <path d="M 6.92 8 h -2.31 M 5.61 7 4.61 8 l 1 1" />
      <path d="M 9.08 8 h 2.31 M 10.39 7 11.39 8 l -1 1" />
    </Svg>
  )
}

export function IconRowDelete(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.02" y="3.44" width="9.96" height="9.13" rx="0.66" />
      <path d="M 3.02 6.51 h 9.96 M 3.02 9.49 h 9.96" strokeWidth="1" />
      <path d="m 6.01 6.92 3.98 2.16 M 9.99 6.92 6.01 9.08" />
    </Svg>
  )
}

export function IconColDelete(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.44" y="3.02" width="9.13" height="9.96" rx="0.66" />
      <path d="M 6.51 3.02 v 9.96 M 9.49 3.02 v 9.96" strokeWidth="1" />
      <path d="m 6.92 6.01 2.16 3.98 M 9.08 6.01 6.92 9.99" />
    </Svg>
  )
}

export function IconBorderAll(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.02" y="3.02" width="9.96" height="9.96" rx="0.42" />
      <path d="M 3.02 8 h 9.96 M 8 3.02 v 9.96" />
    </Svg>
  )
}

export function IconBorderOuter(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.02" y="3.02" width="9.96" height="9.96" rx="0.42" />
      <path
        d="M 3.02 8 h 9.96 M 8 3.02 v 9.96"
        strokeWidth="1"
        strokeDasharray="1.5 1.7"
        opacity="0.55"
      />
    </Svg>
  )
}

export function IconBorderInner(props: IconProps) {
  return (
    <Svg {...props}>
      <rect
        x="3.02"
        y="3.02"
        width="9.96"
        height="9.96"
        rx="0.42"
        strokeWidth="1"
        strokeDasharray="1.5 1.7"
        opacity="0.55"
      />
      <path d="M 3.02 8 h 9.96 M 8 3.02 v 9.96" />
    </Svg>
  )
}

export function IconBorderNone(props: IconProps) {
  return (
    <Svg {...props}>
      <rect
        x="3.02"
        y="3.02"
        width="9.96"
        height="9.96"
        rx="0.42"
        strokeWidth="1"
        strokeDasharray="1.5 1.7"
        opacity="0.55"
      />
      <path
        d="M 3.02 8 h 9.96 M 8 3.02 v 9.96"
        strokeWidth="1"
        strokeDasharray="1.5 1.7"
        opacity="0.55"
      />
    </Svg>
  )
}

export function IconBorderTop(props: IconProps) {
  return (
    <Svg {...props}>
      <IconBorderDashedFrame />
      <path d="M 3.02 3.02 h 9.96" />
    </Svg>
  )
}

export function IconBorderBottom(props: IconProps) {
  return (
    <Svg {...props}>
      <IconBorderDashedFrame />
      <path d="M 3.02 12.98 h 9.96" />
    </Svg>
  )
}

export function IconBorderLeft(props: IconProps) {
  return (
    <Svg {...props}>
      <IconBorderDashedFrame />
      <path d="M 3.02 3.02 v 9.96" />
    </Svg>
  )
}

export function IconBorderRight(props: IconProps) {
  return (
    <Svg {...props}>
      <IconBorderDashedFrame />
      <path d="M 12.98 3.02 v 9.96" />
    </Svg>
  )
}

export function IconBorderInsideH(props: IconProps) {
  return (
    <Svg {...props}>
      <IconBorderDashedFrame />
      <path d="M 3.02 8 h 9.96" />
    </Svg>
  )
}

export function IconBorderInsideV(props: IconProps) {
  return (
    <Svg {...props}>
      <IconBorderDashedFrame />
      <path d="M 8 3.02 v 9.96" />
    </Svg>
  )
}

export function IconBorderDiagonalDown(props: IconProps) {
  return (
    <Svg {...props}>
      <IconBorderDashedFrame />
      <path d="M 3.02 3.02 L 12.98 12.98" />
    </Svg>
  )
}

export function IconBorderDiagonalUp(props: IconProps) {
  return (
    <Svg {...props}>
      <IconBorderDashedFrame />
      <path d="M 3.02 12.98 L 12.98 3.02" />
    </Svg>
  )
}

export function IconThemeFonts(props: IconProps) {
  return (
    <Svg {...props}>
      <TextGlyph x={2} y={12} s={11}>
        F
      </TextGlyph>
      <path d="M9.5 12 12 4.5 14.5 12M10.3 9.6h3.4" strokeWidth="1" />
    </Svg>
  )
}

export function IconThemeColors(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="4.89" cy="5.33" r="1.87" />
      <circle cx="11.11" cy="5.33" r="1.87" />
      <circle cx="4.89" cy="11.11" r="1.87" />
      <circle cx="11.11" cy="11.11" r="1.87" fill="currentColor" />
    </Svg>
  )
}

export function IconPageColor(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 8.56 3.36 4.4 7.52 a 1.04 1.04 0 0 0 0 1.44 l 2.64 2.64 a 1.04 1.04 0 0 0 1.44 0 l 4.16 -4.16 z" />
      <path d="M 8.56 3.36 7.2 4.8" />
      <path
        d="M 12.48 10.08 s 1.12 1.36 1.12 2.16 a 1.12 1.12 0 0 1 -2.24 0 c 0 -0.8 1.12 -2.16 1.12 -2.16 z"
        fill="currentColor"
        stroke="none"
      />
    </Svg>
  )
}

export function IconWatermark(props: IconProps) {
  return (
    <Svg {...props}>
      {PAGE}
      <path d="M 5.84 10.7 10.16 5.69" strokeWidth="1" opacity="0.45" />
    </Svg>
  )
}

export function IconPageBorders(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.02" y="3.02" width="9.96" height="9.96" rx="0.66" />
      <rect x="5.01" y="5.01" width="5.98" height="5.98" />
    </Svg>
  )
}

export function IconMargins(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="4.15" y="3" width="7.7" height="10.01" rx="0.62" />
      <rect x="5.84" y="4.69" width="4.31" height="6.62" strokeDasharray="1.6 1.4" />
    </Svg>
  )
}

export function IconOrientation(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.2" y="4.8" width="6" height="8" rx="0.64" />
      <rect x="6" y="7.6" width="7.2" height="5.2" rx="0.64" fill="var(--surface, #fff)" />
      <path d="M 10.4 3.36 a 4 4 0 0 1 2.4 2.08 M 12.8 3.6 v 2 h -2" strokeWidth="1" />
    </Svg>
  )
}

export function IconPageSize(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="4.15" y="3" width="7.7" height="10.01" rx="0.62" />
      <path
        d="M 6.08 8 h 3.85 M 8 6.08 v 3.85 M 7 7 6.08 6.08 m 3.85 0 -0.92 0.92 m 0 2.01 0.92 0.92 m -3.85 0 0.92 -0.92"
        strokeWidth="1"
      />
    </Svg>
  )
}

export const IconColumns = pathIcon(
  'M 2.99 3.45 h 4.1 M 2.99 5.73 h 4.1 M 2.99 8 h 4.1 M 2.99 10.27 h 4.1 M 2.99 12.55 h 4.1 M 8.91 3.45 h 4.1 M 8.91 5.73 h 4.1 M 8.91 8 h 4.1 M 8.91 10.27 h 4.1 M 8.91 12.55 h 4.1',
)

export function IconToc(props: IconProps) {
  return (
    <Svg {...props}>
      {PAGE}
      <path d="M 6.08 5.69 h 3.85 M 7 7.46 h 2.93 M 7 9.23 h 2.93 M 6.08 11 h 3.85" />
    </Svg>
  )
}

export const IconRefresh = pathIcon(
  'M 12.68 6.65 a 4.86 4.86 0 0 0 -9 -1.08 M 3.32 9.35 a 4.86 4.86 0 0 0 9 1.08 M 12.95 3.05 v 2.7 h -2.7 M 3.05 12.95 v -2.7 h 2.7',
)

export function IconFootnote(props: IconProps) {
  return (
    <Svg {...props}>
      <TextGlyph x={1.5} y={12} s={9}>
        AB
      </TextGlyph>
      <TextGlyph x={11.5} y={8} s={7} bold>
        1
      </TextGlyph>
    </Svg>
  )
}

export function IconEndnote(props: IconProps) {
  return (
    <Svg {...props}>
      <TextGlyph x={1.5} y={12} s={9}>
        AB
      </TextGlyph>
      <TextGlyph x={11.3} y={8} s={7} bold>
        n
      </TextGlyph>
    </Svg>
  )
}

export function IconCitation(props: IconProps) {
  // drawn quote marks, not a font glyph: text quotes hug the ascender line, so
  // the old TextGlyph version floated small at the top of the canvas
  return (
    <Svg {...props}>
      <path
        d="M6.9 4.9c-2 .7-3.3 2.3-3.3 4.3 0 1.3.9 2.3 2.1 2.3s2.1-1 2.1-2.2c0-1.2-.8-2.1-1.9-2.1.3-.8 1-1.4 1.9-1.8z"
        fill="currentColor"
        stroke="none"
      />
      <path
        d="M12.9 4.9c-2 .7-3.3 2.3-3.3 4.3 0 1.3.9 2.3 2.1 2.3s2.1-1 2.1-2.2c0-1.2-.8-2.1-1.9-2.1.3-.8 1-1.4 1.9-1.8z"
        fill="currentColor"
        stroke="none"
      />
    </Svg>
  )
}

export const IconBook = pathIcon(
  'M 8 4.09 C 6.96 3.3 5.22 2.95 3.22 3.13 v 9.05 c 2 -0.17 3.74 0.17 4.79 0.96 1.04 -0.78 2.78 -1.13 4.79 -0.96 V 3.13 c -2 -0.17 -3.74 0.17 -4.78 0.96 z M 8 4.09 v 9.05',
)

export function IconCaption(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 3.02 5.1 h 7.06 L 12.98 8 l -2.9 2.91 H 3.02 z" />
      <circle cx="5.51" cy="8" r="0.75" fill="currentColor" stroke="none" />
    </Svg>
  )
}

export function IconIndex(props: IconProps) {
  return (
    <Svg {...props}>
      <TextGlyph x={1.8} y={6.5} s={6.5}>
        A
      </TextGlyph>
      <TextGlyph x={1.8} y={13.5} s={6.5}>
        B
      </TextGlyph>
      <path d="M8 4.5h6M8 8h6M8 11.5h6" />
    </Svg>
  )
}

export function IconWordCount(props: IconProps) {
  return (
    <Svg {...props}>
      <TextGlyph x={1.6} y={8} s={8}>
        123
      </TextGlyph>
      <path d="M2 11h12M2 13.5h8" />
    </Svg>
  )
}

export function IconTranslate(props: IconProps) {
  return (
    <Svg {...props}>
      <TextGlyph x={1.2} y={9} s={8.5}>
        文
      </TextGlyph>
      <path d="M8.8 13.5 11.5 6.5 14.2 13.5M9.7 11.3h3.6" strokeWidth="1" />
    </Svg>
  )
}

export function IconTrackChanges(props: IconProps) {
  return (
    <Svg {...props}>
      {PAGE}
      <path d="M 6.08 6.08 h 3.85 M 6.08 8 h 2.31" />
      <path
        d="M 8.38 12 12.31 8.08 l 0.92 0.92 -3.93 3.93 -1.39 0.46 z"
        fill="var(--surface, #fff)"
      />
    </Svg>
  )
}

export const IconAccept = pathIcon('M 3.91 9.36 7.09 12.55 l 6.83 -7.28')

export const IconReject = pathIcon('m4.5 4.5 9 9M13.5 4.5l-9 9')

export function IconCompare(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="4.15" width="4.24" height="7.7" rx="0.62" />
      <rect x="8.77" y="4.15" width="4.24" height="7.7" rx="0.62" />
      <path d="M 6.46 8 h 3.08 M 8.46 6.92 9.54 8 l -1.08 1.08" strokeWidth="1" />
    </Svg>
  )
}

export function IconZoom(props: IconProps) {
  return (
    <Svg {...props}>
      <Magnifier />
    </Svg>
  )
}

export function IconPageWidth(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.02" y="3.02" width="9.96" height="9.96" rx="0.66" />
      <path
        d="M 4.68 8 h 6.64 M 6.17 6.51 4.68 8 l 1.49 1.49 M 9.83 6.51 11.32 8 l -1.49 1.49"
        strokeWidth="1"
      />
    </Svg>
  )
}

export function IconWholePage(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="4.15" y="3" width="7.7" height="10.01" rx="0.62" />
      <path d="M 6.08 8 h 3.85 M 8 6.08 v 3.85" strokeWidth="1" />
    </Svg>
  )
}

export function IconMultiPage(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.2" y="3.5" width="5.2" height="9" rx="0.5" />
      <rect x="8.6" y="3.5" width="5.2" height="9" rx="0.5" />
      <path d="M 3.5 6 h 2.6 M 3.5 8 h 2.6 M 9.9 6 h 2.6 M 9.9 8 h 2.6" strokeWidth="0.8" />
    </Svg>
  )
}

export function IconAiPanel(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="3.76" width="10.01" height="8.47" rx="0.62" />
      <path d="M 9.39 3.76 v 8.47" />
      <path
        d="M 10.31 6.61 l 0.39 1 1 0.39 -1 0.39 -0.38 1 -0.38 -1 -1 -0.38 1 -0.38 z"
        fill="currentColor"
        stroke="none"
      />
    </Svg>
  )
}

export function IconReadMode(props: IconProps) {
  return <IconBook {...props} />
}

export function IconRuler(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="6.08" width="10.01" height="3.85" rx="0.62" />
      <path
        d="M 5.31 6.08 v 1.54 M 7.23 6.08 v 2.31 M 9.16 6.08 v 1.54 M 11.08 6.08 v 2.31"
        strokeWidth="1"
      />
    </Svg>
  )
}

export function IconNavPane(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="3.76" width="10.01" height="8.47" rx="0.62" />
      <path d="M 6.46 3.76 v 8.47" />
      <path d="M 4 5.69 h 1.54 M 4 7.62 h 1.54 M 4 9.54 h 1.54" strokeWidth="1" />
    </Svg>
  )
}

export function IconSplit(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.02" y="3.02" width="9.96" height="9.96" rx="0.66" />
      <path d="M 3.02 8 h 9.96" strokeWidth="1" />
    </Svg>
  )
}

export function IconPrintLayout(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="4.54" y="3" width="6.93" height="10.01" rx="0.62" />
      <path
        d="M 6.08 5.31 h 3.85 M 6.08 7.23 h 3.85 M 6.08 9.16 h 3.85 M 6.08 11.08 h 2.31"
        strokeWidth="1"
      />
    </Svg>
  )
}

export function IconWebLayout(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="3.76" width="10.01" height="8.47" rx="0.62" />
      <path d="M 3 5.69 h 10.01" />
      <path d="M 4.54 7.62 h 6.93 M 4.54 9.16 h 6.93 M 4.54 10.7 h 4.62" strokeWidth="1" />
    </Svg>
  )
}

export function IconGridlines(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.02" y="3.02" width="9.96" height="9.96" rx="0.66" />
      <path
        d="M 3.02 6.34 h 9.96 M 3.02 9.66 h 9.96 M 6.34 3.02 v 9.96 M 9.66 3.02 v 9.96"
        strokeWidth="1"
      />
    </Svg>
  )
}

export function IconNewWindow(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="5.31" width="7.7" height="7.7" rx="0.62" />
      <path d="M 5.31 5.31 v -1.54 a 0.77 0.77 0 0 1 0.77 -0.77 h 6.16 a 0.77 0.77 0 0 1 0.77 0.77 v 6.16 a 0.77 0.77 0 0 1 -0.77 0.77 h -1.54" />
      <path d="M 6.85 9.16 h 3.08 M 8.39 7.62 v 3.08" />
    </Svg>
  )
}

export function IconArrangeAll(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="3.38" width="10.01" height="4" rx="0.62" />
      <rect x="3" y="8.62" width="10.01" height="4" rx="0.62" />
    </Svg>
  )
}

export function IconSwitchWindows(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="6.08" width="6.93" height="6.16" rx="0.62" />
      <path d="M 5.69 6.08 v -1.54 a 0.77 0.77 0 0 1 0.77 -0.77 h 5.78 a 0.77 0.77 0 0 1 0.77 0.77 v 5.39 a 0.77 0.77 0 0 1 -0.77 0.77 h -2.31" />
    </Svg>
  )
}

export function IconPosition(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="3" width="10.01" height="10.01" rx="0.77" />
      <rect x="5.69" y="5.69" width="4.62" height="4.62" />
    </Svg>
  )
}

export function IconWrapText(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="5.69" width="4.62" height="4.62" />
      <path d="M 9.16 3.38 h 3.85 M 9.16 5.69 h 3.85 M 9.16 8 h 3.85 M 9.16 10.31 h 3.85 M 3 12.62 h 10.01 M 3 3.38 h 4.62" />
    </Svg>
  )
}

export function IconBringForward(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 5.69 5.69 8 3.38 10.31 5.69" />
      <rect x="3" y="8" width="10.01" height="4.62" rx="0.62" />
    </Svg>
  )
}

export function IconBringToFront(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 5.69 6.46 8 4.15 10.31 6.46 M 5.69 3.38 8 1.08 10.31 3.38" />
      <rect x="3" y="9.23" width="10.01" height="3.38" rx="0.62" />
    </Svg>
  )
}

export function IconSendBackward(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="3.38" width="10.01" height="4.62" rx="0.62" />
      <path d="M 5.69 10.31 8 12.62 10.31 10.31" />
    </Svg>
  )
}

export function IconSendToBack(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3" y="3.38" width="10.01" height="3.38" rx="0.62" />
      <path d="M 5.69 9.54 8 11.85 10.31 9.54 M 5.69 12.62 8 14.92 10.31 12.62" />
    </Svg>
  )
}

export function IconDoc(props: IconProps) {
  return (
    <Svg {...props}>
      {PAGE}
      <path d="M 9.54 3 V 4.92 h 1.93" />
      <path d="M 6.08 6.84 h 3.85 M 6.08 8.77 h 3.85 M 6.08 10.7 h 2.7" />
    </Svg>
  )
}

export function IconPaperclip(props: IconProps) {
  return (
    <Svg {...props}>
      <path
        d="M 12.5 7.28 8.18 11.6 a 3.06 3.06 0 0 1 -4.32 -4.32 l 4.5 -4.5 a 2.07 2.07 0 0 1 2.88 2.88 l -4.5 4.5 a 0.99 0.99 0 0 1 -1.44 -1.44 l 4.14 -4.14"
        strokeLinejoin="round"
      />
    </Svg>
  )
}

export const IconCursor = pathIcon('M 3.98 3.01 12.02 8.53 l -3.41 0.81 L 6.99 12.95 3.98 3.01 Z')

export const IconPen = pathIcon(
  'm3 13 .8-3L10.6 3.2a1.4 1.4 0 0 1 2 0l.2.2a1.4 1.4 0 0 1 0 2L6 12.2 3 13Z M9.6 4.2 11.8 6.4',
)

export function IconHighlighterPen(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 5.68 9.4 10.6 4.47 a 1.21 1.21 0 0 1 1.77 0 l -0.84 -0.84 0.84 0.84 a 1.21 1.21 0 0 1 0 1.77 L 7.44 11.16 l -2.42 0.65 0.65 -2.42 Z" />
      <path d="M 3.35 13.58 h 9.3" strokeWidth="1" opacity="0.5" />
    </Svg>
  )
}

export function IconPencilInk(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M4.2 11.8 3 13l1.2-3.3L10.5 3.4a1.3 1.3 0 0 1 1.9 0l.2.2a1.3 1.3 0 0 1 0 1.9L6.3 11.8H4.2Z" />
      <path d="M4.2 9.7h2.1v2.1" />
      <path d="M9.4 4.5 11.5 6.6" />
      <path d="M3.2 14.2h3" strokeDasharray="0.8 1" />
    </Svg>
  )
}

export const IconEraser = pathIcon(
  'm8.3 3.6 4.1 4.1a1.2 1.2 0 0 1 0 1.7L9.6 12.2H6.8L3.6 9a1.2 1.2 0 0 1 0-1.7l3-3a1.2 1.2 0 0 1 1.7 0Z M5.5 5.8 10.2 10.5 M6.8 12.2h6.4',
)

export function IconTextBox(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.99" y="3.77" width="10.01" height="8.47" rx="0.77" />
      <path d="M 5.69 6.07 h 4.62 M 8 6.07 v 4.23" />
    </Svg>
  )
}

export function IconWordArt(props: IconProps) {
  return (
    <Svg {...props}>
      {/* stylized A with gradient effect hint */}
      <path d="M8 3 3.5 13h2.3l1-2.5h2.4l1 2.5h2.3L8 3Z" />
      <path d="M5.6 9.2h4.8" />
    </Svg>
  )
}

export function IconShading(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.99" y="3.44" width="10.01" height="9.54" rx="0.46" />
      <path
        d="M 2.99 7.7 7.25 3.44 M 2.99 11.9 11.45 3.44 M 5.5 12.98 13 5.48 M 9.2 12.98 13 9.18"
        opacity="0.55"
      />
    </Svg>
  )
}

export function IconCheckbox(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.99" y="2.99" width="10.01" height="10.01" rx="1.37" />
    </Svg>
  )
}

export function IconCheckboxChecked(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.99" y="2.99" width="10.01" height="10.01" rx="1.37" />
      <path d="M 5.45 8.27 l 1.91 2 3.37 -4.19" />
    </Svg>
  )
}

export const IconStyles = pathIcon(
  'M 1.6 13.4 5.6 2.6 l 4 10.8 M 3 9.6 h 5.2 M 9.6 12.2 l 4.3 -4.3 1.3 1.3 -4.3 4.3 q -1 0.9 -2.3 0.5 q 0.3 -1.1 1 -1.8 z',
  1.3,
)

export function IconStylesPane(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2" y="2.5" width="12" height="11" rx="1" />
      <path d="M 4 10.6 5.9 5.6 7.8 10.6 M 4.7 9 7.1 9" />
      <path d="M 9.6 6 12.2 6 M 9.6 8.2 12.2 8.2 M 9.6 10.4 12.2 10.4" />
    </Svg>
  )
}

export function IconReplace(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M 2.5 6 2.5 3.5 7 3.5" />
      <path d="M 5.3 1.9 7 3.5 5.3 5.1" />
      <path d="M 13.5 10 13.5 12.5 9 12.5" />
      <path d="M 10.7 14.1 9 12.5 10.7 10.9" />
      <rect x="8.5" y="2" width="5" height="5" rx="0.8" />
      <rect x="2.5" y="9" width="5" height="5" rx="0.8" />
    </Svg>
  )
}

export function IconSelectAll(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.5" y="2.5" width="11" height="11" rx="1" strokeDasharray="2 1.4" />
      <path d="M 5 8.2 7 10.2 11 6.2" />
    </Svg>
  )
}

export function IconMail(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.5" y="3.5" width="11" height="9" rx="1" />
      <path d="M 2.9 4.4 8 8.4 13.1 4.4" />
    </Svg>
  )
}

export const IconMergeField = pathIcon('M 6.4 4.2 3.6 8l2.8 3.8 M 11.2 4.2 14 8l-2.8 3.8')
