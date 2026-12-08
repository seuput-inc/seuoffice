/** Ribbon and UI SVG icons for PDF; shared glyphs delegate to @seuoffice/ui. */
import { cloneElement, type ReactElement, type ReactNode, type SVGProps } from 'react'
import {
  RibbonIconSvg,
  IconMoon as _IconMoon,
  IconAlert as _IconAlert,
  IconCrop as _IconCrop,
  IconEye as _IconEye,
  IconEyeOff as _IconEyeOff,
  IconFlipH as _IconFlipH,
  IconFlipV as _IconFlipV,
  IconLink as _IconLink,
  IconLock as _IconLock,
  IconPrint as _IconPrint,
  IconRedo as _IconRedo,
  IconRemoveBg as _IconRemoveBg,
  IconReplacePicture as _IconReplacePicture,
  IconRotateLeft as _IconRotateLeft,
  IconRotateRight as _IconRotateRight,
  IconSave as _IconSave,
  IconSearch as _IconSearch,
  IconTrash as _IconTrash,
  IconUndo as _IconUndo,
} from '@seuoffice/ui'

export function Icon({
  size = 28,
  children,
}: {
  size?: number
  children: ReactNode
}): ReactElement {
  return <RibbonIconSvg size={size}>{children}</RibbonIconSvg>
}

type Shape = string | ReactElement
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
const e = (cx: number, cy: number, rx: number, ry: number) => (
  <ellipse cx={cx} cy={cy} rx={rx} ry={ry} />
)
const sp = (d: string, props: SVGProps<SVGPathElement>) => <path d={d} {...props} />
const renderShape = (s: Shape, key: number): ReactElement =>
  typeof s === 'string' ? <path key={key} d={s} /> : cloneElement(s, { key })
const g =
  (...shapes: Shape[]) =>
  (): ReactElement => <Icon>{shapes.map(renderShape)}</Icon>
const g18 =
  (...shapes: Shape[]) =>
  (): ReactElement => <Icon size={18}>{shapes.map(renderShape)}</Icon>
const p = g
const dot = (cx: number, cy: number, rad = 0.9) =>
  c(cx, cy, rad, { fill: 'currentColor', stroke: 'none' })
const dash = (strokeDasharray: string): SVGProps<SVGPathElement & SVGRectElement> => ({
  strokeDasharray,
})
const SPARKLE_14 =
  'M17 14L17.2579 14.697C17.5961 15.611 17.7652 16.068 18.0986 16.4014C18.432 16.7348 18.889 16.9039 19.803 17.2421L20.5 17.5L19.803 17.7579C18.889 18.0961 18.432 18.2652 18.0986 18.5986C17.7652 18.932 17.5961 19.389 17.2579 20.303L17 21L16.7421 20.303C16.4039 19.389 16.2348 18.932 15.9014 18.5986C15.568 18.2652 15.111 18.0961 14.197 17.7579L13.5 17.5L14.197 17.2421C15.111 16.9039 15.568 16.7348 15.9014 16.4014C16.2348 16.068 16.4039 15.611 16.7421 14.697L17 14Z'
const SPARKLE_12 =
  'M17 12L17.2579 12.697C17.5961 13.611 17.7652 14.068 18.0986 14.4014C18.432 14.7348 18.889 14.9039 19.803 15.2421L20.5 15.5L19.803 15.7579C18.889 16.0961 18.432 16.2652 18.0986 16.5986C17.7652 16.932 17.5961 17.389 17.2579 18.303L17 19L16.7421 18.303C16.4039 17.389 16.2348 16.932 15.9014 16.5986C15.568 16.2652 15.111 16.0961 14.197 15.7579L13.5 15.5L14.197 15.2421C15.111 14.9039 15.568 14.7348 15.9014 14.4014C16.2348 14.068 16.4039 13.611 16.7421 12.697L17 12Z'

const aiSvg =
  (sized: number | undefined, ...ds: string[]) =>
  (): ReactElement => (
    <svg
      width={sized}
      height={sized}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      {ds.map((d, i) => (
        <path key={i} d={d} />
      ))}
    </svg>
  )

// ---- Shared suite icons (@seuoffice/ui) ----
export const IconProtect = () => <_IconLock size={28} />
export const IconSearch = () => <_IconSearch size={28} />
export const IconPrint = () => <_IconPrint size={28} />
export const IconUndo = () => <_IconUndo size={20} />
export const IconRedo = () => <_IconRedo size={20} />
export const IconSave = () => <_IconSave size={20} />
export const IconTrash = () => <_IconTrash size={18} />
export const IconRotateCw = () => <_IconRotateRight size={18} />
export const IconRotateCcw = () => <_IconRotateLeft size={18} />
export const IconSwapImage = () => <_IconReplacePicture size={18} />
export const IconFlipH = () => <_IconFlipH size={18} />
export const IconFlipV = () => <_IconFlipV size={18} />
export const IconCrop = () => <_IconCrop size={18} />
export const IconCutout = () => <_IconRemoveBg size={18} />
export const IconFieldPreview = () => <_IconEye size={28} />
export const IconEye = ({ size = 16 }: { size?: number }) => <_IconEye size={size} />
export const IconEyeOff = ({ size = 16 }: { size?: number }) => <_IconEyeOff size={size} />
export const IconAlert = ({ size = 13 }: { size?: number }) => <_IconAlert size={size} />
export const IconLink = ({ size = 16 }: { size?: number }) => <_IconLink size={size} />

// ---- PDF-specific path icons ----
export const IconSquiggly = p(
  'M4.2 13.1 C5.7 10.4 7.2 10.4 8.7 13.1 C10.2 15.8 11.7 15.8 13.2 13.1 C14.7 10.4 16.2 10.4 17.7 13.1 C19.2 15.8 20.7 15.8 22.2 13.1',
)
export const IconEditText = p(
  'M5 5.5 L14.5 5.5 M9.75 5.5 L9.75 15.5 M7.5 15.5 L12 15.5 M16.7 10.3 L19.7 13.3 L13.4 19.6 L10.4 20.1 L10.9 17.1 Z',
)
export const IconInk = p(
  'M16.15 4.85 L19.15 7.85 L8.9 18.1 L4.9 19.1 L5.9 15.1 Z M14.15 6.85 L17.15 9.85',
)
export const IconArrow = p('M4.5 19.2 L19.5 4.8 M12.9 4.8 L19.5 4.8 L19.5 11.4')
export const IconNote = p(
  'M4.5 5.57 L19.5 5.57 L19.5 15.21 L10.93 15.21 L6.64 18.43 L6.64 15.21 L4.5 15.21 Z M8.25 9.32 L15.75 9.32 M8.25 12 L13.07 12',
)
export const IconCaret = p('M5.8 16.2 L12 9.4 L18.2 16.2')
export const IconPolygon = p('M12 4.2 L19.6 9.7 L16.7 18.7 L7.3 18.7 L4.4 9.7 Z')
export const IconSign = p(
  'M5.5 15.1 C7.8 12.3 9.5 9 9.2 7 C9 5.7 7.9 5.9 7.6 7.4 C7.2 9.6 8.6 13.4 10.5 14.9 C12 16.1 13.9 15.3 14.7 13.8 C15.1 13 15.9 13 16.3 13.8 C16.7 14.7 17.7 15 18.5 14.4 M4.75 18.6 L19.25 18.6',
)
export const IconBates = p('M9 5 L7 19 M13 5 L11 19 M6.5 9 L17.5 9 M5.8 14 L16.8 14')
export const IconSignatures = p(
  'M12 4 L18.5 6.4 V11.4 C18.5 15 15.9 18 12 19.6 C8.1 18 5.5 15 5.5 11.4 V6.4 Z M9.2 11.8 L11.2 13.8 L15 9.9',
)
export const IconFormAiFill = p(
  'M5 4.5 H15 L19 8.5 V19.5 H5 Z M8 11 H13 M8 14.5 H11.5 M17 12.5 L17.7 14.3 L19.5 15 L17.7 15.7 L17 17.5 L16.3 15.7 L14.5 15 L16.3 14.3 Z',
)
export const IconFormText = p('M5 6 H19 M12 6 V19 M8.5 19 H15.5')
export const IconFormCheck = p('M4.5 12.5 L9.5 17.5 L19.5 6.5')
export const IconFormCross = p('M6 6 L18 18 M18 6 L6 18')
export const IconConvertPdf = p(
  'M5.6 9.6 A 7.1 7.1 0 0 1 18.1 7.7 M18.4 4.3 L18.4 7.9 L14.8 7.9 M18.4 14.4 A 7.1 7.1 0 0 1 5.9 16.3 M5.6 19.7 L5.6 16.1 L9.2 16.1',
)
export const IconNight = () => <_IconMoon size={28} />
export const IconRotateL = p(
  'M8.28 10.3 L4.53 10.3 L4.53 6.55 M4.75 9.98 A 7.5 7.5 0 1 1 4.53 12.98',
)
export const IconRotateR = p(
  'M15.72 10.3 L19.47 10.3 L19.47 6.55 M19.25 9.98 A 7.5 7.5 0 1 0 19.47 12.98',
)
export const IconDeletePage = p(
  'M7.7 4.5 H13.7 L17.2 8 V18.5 A1 1 0 0 1 16.2 19.5 H7.7 A1 1 0 0 1 6.7 18.5 V5.5 A1 1 0 0 1 7.7 4.5 Z M13.7 4.5 V8 H17.2 M9.7 11.75 L14.2 16.25 M14.2 11.75 L9.7 16.25',
)
export const IconExtract = p(
  'M7.2 4.5 H13.2 L16.7 8 V11.5 M6.2 5.5 V18.5 A1 1 0 0 0 7.2 19.5 H11.2 M14.95 13.5 V19 M12.2 16.5 L14.95 19.25 L17.7 16.5',
)
export const IconInsertPdf = p(
  'M7.7 4.5 H13.7 L17.2 8 V18.5 A1 1 0 0 1 16.2 19.5 H7.7 A1 1 0 0 1 6.7 18.5 V5.5 A1 1 0 0 1 7.7 4.5 Z M13.7 4.5 V8 H17.2 M11.95 11 V17 M8.95 14 H14.95',
)
export const IconReverse = p(
  'M9 5.5 L9 18 M6.5 8 L9 5.5 L11.5 8 M15 6 L15 18.5 M12.5 16 L15 18.5 L17.5 16',
)
export const IconMergePdf = p(
  'M4.5 6.5 H8.5 V17.5 H4.5 Z M15.5 6.5 H19.5 V17.5 H15.5 Z M10 9 L12 12 L10 15 M14 9 L12 12 L14 15',
)
export const IconCropPages = p('M7.5 4.5 V16.5 H19.5 M4.5 7.5 H16.5 V19.5')
export const IconFitWidth = p(
  'M4.5 5.57 L4.5 18.43 M19.5 5.57 L19.5 18.43 M7.71 12 L16.29 12 M10.07 9.64 L7.71 12 L10.07 14.36 M13.93 9.64 L16.29 12 L13.93 14.36',
)
export const IconHand = p(
  'M8.5 13 V7 A1.25 1.25 0 0 1 11 7 V11.5 M11 11 V5.75 A1.25 1.25 0 0 1 13.5 5.75 V11 M13.5 11 V6.75 A1.25 1.25 0 0 1 16 6.75 V11.5 M16 9.5 A1.25 1.25 0 0 1 18.5 9.5 V14 C18.5 17.3 16 19.5 13 19.5 H12 C9.8 19.5 8.4 18.5 7.2 16.9 L4.8 13.5 A1.3 1.3 0 0 1 6.8 11.9 L8.5 13.6',
)
export const IconDrawColor = p(
  'M12 4.5 C14.2 7.3 17.25 9.2 17.25 12.4 C17.25 15.4 14.9 17.5 12 17.5 C9.1 17.5 6.75 15.4 6.75 12.4 C6.75 9.2 9.8 7.3 12 4.5 Z',
)

// ---- PDF-specific composite icons ----
export const IconThumbs = g18(
  r(4.5, 5, 6, 6.5, 1),
  r(4.5, 14, 6, 5, 1),
  'M14 6 L19.5 6 M14 10 L19.5 10 M14 15 L19.5 15 M14 18 L19.5 18',
)
export const IconHighlight = g(
  'M6.04 15.09 L13.54 7.59 L16.63 10.68 L9.13 18.18 L6.04 18.18 L6.04 15.09 Z M13.54 6.71 L15.75 4.5 L18.84 7.59 L16.63 9.79',
  sp('M5.16 19.5 L17.51 19.5', { strokeWidth: 2.2 }),
)
export const IconUnderline = g(
  'M7.56 4.5 L7.56 11.17 A 4.44 4.44 0 0 0 16.44 11.17 L16.44 4.5',
  sp('M5.89 19.5 L18.11 19.5', { strokeWidth: 1.85 }),
)
export const IconStrike = g(
  'M16.29 7.21 C15.72 5.52 14.03 4.5 12 4.5 C9.52 4.5 7.71 5.85 7.71 7.88 C7.71 9.46 8.73 10.36 10.65 10.93 M8.62 16.91 C9.18 18.48 10.87 19.5 13.02 19.5 C15.5 19.5 17.41 18.26 17.41 16.12 C17.41 15.44 17.3 14.88 16.96 14.42',
  sp('M4.67 12.28 L19.33 12.28', { strokeWidth: 1.65 }),
)
export const IconRect = g(r(4.5, 6.64, 15, 10.71, 1.07))
export const IconEllipse = g(e(12, 12, 7.5, 5.57))
export const IconCertSign = g(
  c(12, 9.5, 4.5),
  'M9.6 9.6 L11.2 11.2 L14.6 7.8 M9 13.4 L7.5 19.5 L12 17.4 L16.5 19.5 L15 13.4',
)
export const IconMeasure = g(r(3.5, 9, 17, 7, 1), 'M7.5 9 V12 M12 9 V13.5 M16.5 9 V12')
export const IconPreviousField = g(r(6, 4.5, 12, 15, 1.5), 'M14.5 8 L10.5 12 L14.5 16')
export const IconNextField = g(r(6, 4.5, 12, 15, 1.5), 'M9.5 8 L13.5 12 L9.5 16')
export const IconCompleteForm = g(r(4.5, 5, 15, 14, 1.5), 'M8 12 L10.8 14.8 L16.5 9')
export const IconFieldText = g(
  r(3.5, 7, 17, 10, 1.5),
  'M7 10.5 H12 M9.5 10.5 V14',
  sp('M15.5 10 V14.5', dash('1.2 1.6')),
)
export const IconFieldCheckbox = g(r(5, 5, 14, 14, 2), 'M8.5 12 L11 14.5 L15.5 9.5')
export const IconFieldSignature = g(
  r(3.5, 5.5, 17, 13, 1.5, dash('2 1.6')),
  'M6.5 14.5 C8 11.5 9 9.5 9.2 8.8 C9.4 9.6 9.4 12 10.8 13.6 C11.8 14.7 13 13.6 13.6 12.8 C14 12.3 14.5 12.5 14.8 13.1 C15.2 13.9 16.2 14.3 17.5 13.5',
)
export const IconFieldDate = g(
  r(3.5, 5.5, 17, 14, 1.5),
  'M3.5 9.5 H20.5 M8 3.5 V7 M16 3.5 V7 M7 13 H9 M11 13 H13 M15 13 H17 M7 16 H9 M11 16 H13',
)
export const IconFieldRadio = g(c(12, 12, 7.5), c(12, 12, 3, { fill: 'currentColor' }))
export const IconFieldChoice = g(r(3.5, 7, 17, 10, 1.5), 'M7 12 H12 M15 10.5 L17 13.5 L19 10.5')
export const IconFieldDetect = g(
  'M4 8 V5.5 A1.5 1.5 0 0 1 5.5 4 H8 M16 4 H18.5 A1.5 1.5 0 0 1 20 5.5 V8 M20 16 V18.5 A1.5 1.5 0 0 1 18.5 20 H16 M8 20 H5.5 A1.5 1.5 0 0 1 4 18.5 V16',
  r(7.5, 9.5, 9, 5, 1),
)
export const IconFieldArrange = g('M4 3.5 V20.5', r(7, 6, 13, 4.5, 1), r(7, 13.5, 8, 4.5, 1))
export const IconFieldKeep = g(
  r(3.5, 4, 11, 7, 1.5),
  r(9.5, 13, 11, 7, 1.5),
  'M17 6.5 H20.5 M18.75 4.75 V8.25',
)
export const IconInsertImage = g(
  r(4.5, 6, 11.5, 9.5, 1),
  c(8, 9.2, 1.1),
  'M4.8 13.6 L8 11.2 L11 13.4 L13.2 11.8 L15.8 13.9 M18.6 13.4 V19 M15.8 16.2 H21.4',
)
export const IconEditImage = g(
  r(4.5, 6, 12.5, 10, 1),
  c(8.3, 9.4, 1.1),
  'M4.8 14 L8.3 11.4 L11.5 13.7 L13.8 12 M14.2 18.9 L19.7 13.4 A1.06 1.06 0 0 0 18.2 11.9 L12.7 17.4 L12.2 19.4 Z',
)
export const IconSpread = g(r(4.5, 6, 6.5, 12, 1), r(13, 6, 6.5, 12, 1))
export const IconSinglePage = g(r(6.81, 4.5, 10.38, 15, 1.15))
export const IconWatermark = g(
  r(4.5, 5.04, 15, 13.93, 1.07),
  'M7.71 15.75 L15.75 7.71 M7.71 11.46 L11.46 7.71 M12.54 15.75 L16.29 12',
)
export const IconProps = g(c(12, 12, 7.5), 'M12 10.96 L12 15.65', dot(12, 8.46, 0.94))
export const IconInsertBlank = g(
  r(6.7, 4.5, 10.5, 15, 1, dash('2.2 1.8')),
  'M11.95 9.5 V14.5 M9.45 12 H14.45',
)
export const IconRotateAll = g(
  r(8.5, 8.5, 7, 9, 0.8),
  'M6.2 6.2 A 8.2 8.2 0 0 1 17.8 6.2 M17.8 3.4 L17.8 6.4 L14.8 6.4 M17.8 17.8 A 8.2 8.2 0 0 1 6.2 17.8 M6.2 20.6 L6.2 17.6 L9.2 17.6',
)
export const IconSplitPdf = g(
  r(4.5, 6.5, 6.2, 11, 0.8),
  r(13.3, 6.5, 6.2, 11, 0.8),
  'M12 4.6 V7 M12 9.4 V11.8 M12 14.2 V16.6 M12 19 V19.4',
)
export const IconMergePages = g(r(5, 4.5, 14, 15, 1), 'M12 4.5 V19.5 M5 12 H19')
export const IconReplacePages = g(r(4.5, 7.5, 9, 12, 1), r(10.5, 4.5, 9, 12, 1, dash('2.2 1.8')))
export const IconSplitPages = g(
  r(5, 4.5, 14, 15, 1),
  sp('M12 4.5 V19.5', dash('2.2 1.8')),
  'M8.2 12 L5.8 12 M6.6 10.8 L5.4 12 L6.6 13.2 M15.8 12 L18.2 12 M17.4 10.8 L18.6 12 L17.4 13.2',
)
export const IconPageSize = g(r(4.5, 4.5, 15, 15, 1), r(8.5, 8.5, 7, 9, 0.8, dash('2 1.6')))
export const IconExportImg = g(
  r(4.5, 6.75, 15, 10.5, 1),
  c(9, 10.55, 1.2),
  'M4.8 14.95 L9 11.75 L12.4 14.35 L15 12.35 L19.2 15.75',
)
export const IconImagesToPdf = g(
  'M7.5 5.5 A1 1 0 0 1 8.5 4.5 H18.5 A1 1 0 0 1 19.5 5.5 V13.5',
  r(4.5, 7.5, 12, 11, 1),
  c(8.4, 11, 1.1),
  'M4.8 16.6 L8.6 13.7 L11.6 15.9 L13.6 14.4 L16.2 16.4',
)
export const IconDuplex = g(
  r(4.5, 5, 7, 14, 1),
  'M6.75 9 H9.25 M6.75 11.5 H9.25 M6.75 14 H8.25',
  r(12.5, 5, 7, 14, 1, dash('2.2 1.8')),
)
export const IconOverlay = g(
  r(8, 4.5, 11.5, 13, 1, dash('2.2 1.8')),
  r(4.5, 7.5, 11.5, 12, 1),
  'M7.5 12 H13 M7.5 14.5 H13 M7.5 17 H11',
)
export const IconStripAnnots = g(
  'M4.5 5.5 H16.5 V13 H10 L6.8 15.6 V13 H4.5 Z',
  'M7.5 8.4 H13.5 M7.5 10.4 H11.5',
  'M15.2 15.7 L19.3 19.8 M19.3 15.7 L15.2 19.8',
)
export const IconBlankPages = g(
  r(4.5, 4.5, 10, 14, 1, dash('2.2 1.8')),
  c(15.5, 14.5, 3.2),
  'M17.8 16.8 L20.2 19.2',
)
export const IconCompress = g(
  r(8, 4.5, 8, 15, 1),
  'M3.5 12 H6.2 M5 10.6 L6.4 12 L5 13.4 M20.5 12 H17.8 M19 10.6 L17.6 12 L19 13.4',
)
export const IconLockPdf = g(
  r(4.5, 4.5, 7, 15, 1),
  'M6.5 9 H9.5 M6.5 11.5 H9.5 M6.5 14 H8.5',
  r(13, 13, 7, 6, 1),
  'M14.75 13 V11 A1.75 1.75 0 0 1 18.25 11 V13 M16.5 15.2 V16.8',
)
export const IconUnlockPdf = g(
  r(4.5, 4.5, 7, 15, 1),
  'M6.5 9 H9.5 M6.5 11.5 H9.5 M6.5 14 H8.5',
  r(13, 13, 7, 6, 1),
  'M14.75 13 V8.6 A1.75 1.75 0 0 1 18.25 8.6 V9.6 M16.5 15.2 V16.8',
)
export const IconRepairPdf = () => (
  <Icon>
    <rect x="6.5" y="4.5" width="11" height="15" rx="1" />
    <g transform="rotate(-40 12 12.5)">
      <rect x="7.75" y="10.7" width="8.5" height="3.6" rx="1.8" />
      <path d="M10.6 10.7 V14.3 M13.4 10.7 V14.3" />
    </g>
  </Icon>
)
export const IconToText = g(
  'M7.7 4.5 H13.7 L17.2 8 V18.5 A1 1 0 0 1 16.2 19.5 H7.7 A1 1 0 0 1 6.7 18.5 V5.5 A1 1 0 0 1 7.7 4.5 Z',
  'M13.7 4.5 V8 H17.2',
  'M9.45 11.25 H14.45 M9.45 13.75 H14.45 M9.45 16.25 H12.45',
)
export const IconPdfTools = g(
  r(4.5, 8.5, 15, 10.5, 1),
  'M9.5 8.5 V6.5 A1 1 0 0 1 10.5 5.5 H13.5 A1 1 0 0 1 14.5 6.5 V8.5 M4.5 12.75 H10.5 M13.5 12.75 H19.5 M10.5 11.5 H13.5 V14 H10.5 Z',
)
export const IconFitPage = g(
  r(7, 4.5, 10, 15, 1),
  'M12 8 L12 16 M9.8 10.2 L12 8 L14.2 10.2 M9.8 13.8 L12 16 L14.2 13.8',
)
export const IconOutline = g(
  'M4.84 4.78 L19.5 4.78 M8.22 9.29 L19.5 9.29 M8.22 13.8 L19.5 13.8 M11.61 18.32 L19.5 18.32',
  dot(5.4, 9.29),
  dot(5.4, 13.8),
  dot(8.79, 18.32),
)
export const IconLayerUp = g(r(9.5, 4.5, 10, 10, 1), 'M14.5 19.5 H5.5 A1 1 0 0 1 4.5 18.5 V9.5')
export const IconLayerDown = g18(r(4.5, 9.5, 10, 10, 1), 'M9.5 4.5 H18.5 A1 1 0 0 1 19.5 5.5 V14.5')
export const IconOpacity = g18(
  'M12 3.5 C12 3.5 5.5 10 5.5 14.5 A6.5 6.5 0 0 0 18.5 14.5 C18.5 10 12 3.5 12 3.5 Z M12 18.2 A3.7 3.7 0 0 1 8.3 14.5',
)

/* dropdown chevron, same glyph as slides' RbCaret */
export const RbCaret = () => (
  <svg className="rb-caret" width="10" height="10" viewBox="0 0 24 24" fill="none" aria-hidden>
    <path
      d="M5.5 9.25 12 15.75l6.5-6.5"
      stroke="currentColor"
      strokeWidth="2.6"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
  </svg>
)

export const IconAiSummarize = aiSvg(
  undefined,
  'M13.875 21H12H6.5C5.39543 21 4.5 20.1046 4.5 19V5C4.5 3.89543 5.39543 3 6.5 3H17.5C18.6046 3 19.5 3.89543 19.5 5V9V12V13 M8.00001 7H16 M8.00007 10.2032H14.0001 M8.00007 13.4062H12.0001',
  SPARKLE_14,
)
export const IconAiReadPages = aiSvg(
  undefined,
  'M3.5 7.5V5C3.5 4.17157 4.17157 3.5 5 3.5H7.5 M16.5 3.5H19C19.8284 3.5 20.5 4.17157 20.5 5V7.5 M3.5 16.5V19C3.5 19.8284 4.17157 20.5 5 20.5H7.5 M7.5 8H13.5 M7.5 11.5H12 M7.5 15H10',
  SPARKLE_12,
)
export const IconAiTranslate = aiSvg(
  28,
  'M3.5 5.5H11.5 M7.5 3.5V5.5 M10 5.5C9.3 8.6 7.4 11.2 4.5 12.8 M5.5 8C6.4 9.8 7.8 11.3 9.5 12.3 M12 20.5L15.5 11.5L19 20.5 M13.2 17.5H17.8',
)
export const IconAiKeyPoints = aiSvg(undefined, 'M4 5H20 M4 9H16 M4 13H11 M4 17H10', SPARKLE_14)
