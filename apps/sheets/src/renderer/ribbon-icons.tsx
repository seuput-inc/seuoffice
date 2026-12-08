import { createElement, type ReactElement, type ReactNode } from 'react'

/// Ribbon icon set drawn to the shared icon standard: 24x24 canvas with
/// 1.5-unit strokes, round caps and round joins.
function Icon({ children }: { readonly children: ReactNode }): ReactElement {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  )
}

const svg = (...children: ReactNode[]): ReactElement => createElement(Icon, null, ...children)
const dot = (cx: number, cy: number, r: number, stroke = false): ReactElement => (
  <circle cx={cx} cy={cy} r={r} {...(stroke ? {} : { fill: 'currentColor', stroke: 'none' })} />
)
const rect = (
  x: number,
  y: number,
  width: number,
  height: number,
  rx: number,
  dash?: string,
): ReactElement => (
  <rect
    x={x}
    y={y}
    width={width}
    height={height}
    rx={rx}
    {...(dash ? { strokeDasharray: dash } : {})}
  />
)
const p = (...ds: string[]): ReactElement => svg(...ds.map((d, i) => <path key={i} d={d} />))

/// Thin dropdown chevron, copied from the slides ribbon's RbCaret.
export function CaretIcon(): ReactElement {
  return (
    <svg className="chev" width="10" height="10" viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <path
        d="M5.5 9.25 12 15.75l6.5-6.5"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}

/// Border-menu glyphs (16-canvas): dashed frame + solid edges.
function BorderSvg({ children }: { readonly children: ReactNode }): ReactElement {
  return (
    <svg
      className="border-icon"
      width="16"
      height="16"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.3"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  )
}
const borderSvg = (...children: ReactNode[]): ReactElement =>
  createElement(BorderSvg, null, ...children)

const SOLID_FRAME = <rect x="3.02" y="3.02" width="9.96" height="9.96" rx="0.42" />
const DASHED_FRAME = (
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
const DASHED_CROSS = (
  <path
    d="M 3.02 8 h 9.96 M 8 3.02 v 9.96"
    strokeWidth="1"
    strokeDasharray="1.5 1.7"
    opacity="0.55"
  />
)
const borderEdge = (d: string): ReactElement => borderSvg(DASHED_FRAME, <path d={d} />)

export const BorderAllIcon = (): ReactElement =>
  borderSvg(SOLID_FRAME, <path d="M 3.02 8 h 9.96 M 8 3.02 v 9.96" />)
export const BorderOuterIcon = (): ReactElement => borderSvg(SOLID_FRAME, DASHED_CROSS)
export const BorderThickOuterIcon = (): ReactElement =>
  borderSvg(
    <rect x="3.22" y="3.22" width="9.56" height="9.56" rx="0.42" strokeWidth="2.1" />,
    DASHED_CROSS,
  )
export const BorderTopIcon = (): ReactElement => borderEdge('M 3.02 3.02 h 9.96')
export const BorderBottomIcon = (): ReactElement => borderEdge('M 3.02 12.98 h 9.96')
export const BorderLeftIcon = (): ReactElement => borderEdge('M 3.02 3.02 v 9.96')
export const BorderRightIcon = (): ReactElement => borderEdge('M 12.98 3.02 v 9.96')
export const BorderNoneIcon = (): ReactElement => borderSvg(DASHED_FRAME, DASHED_CROSS)

/// Quick-access save button — standard floppy glyph shared across all apps.
export function SaveIcon(): ReactElement {
  return p(
    'M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z',
    'M17 21v-8H7v8',
    'M7 3v5h8V3',
  )
}

/// Save As keeps the floppy silhouette and adds the familiar pencil overlay.
export function SaveAsIcon(): ReactElement {
  return p(
    'M12.25 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v1.25',
    'M7 21v-8h5',
    'M7 3v5h8V3',
    'm13.25 19.5.75-3.25 5.75-5.75 2.5 2.5-5.75 5.75-3.25.75Z',
    'm18.75 11.5 2.5 2.5',
  )
}

/// Quick-access undo/redo — design-supplied geometry shared across ribbons.
export function UndoIcon(): ReactElement {
  return p(
    'M5.91026 4L2.5 7.14791L5.91026 10.8205',
    'M3.96154 7.41028H15.1636C18.5169 7.41028 21.3646 10.1484 21.4953 13.5C21.6334 17.0416 18.707 20.0769 15.1636 20.0769H6.88384',
  )
}

export function RedoIcon(): ReactElement {
  return p(
    'M18.0897 4L21.5 7.14791L18.0897 10.8205',
    'M20.0385 7.41028H8.83636C5.4831 7.41028 2.63537 10.1484 2.5047 13.5C2.36657 17.0416 5.29296 20.0769 8.83636 20.0769H17.1162',
  )
}

const SPARKLE_ICON = p(
  'M12 4.75 13.9 10.1 19.25 12l-5.35 1.9L12 19.25l-1.9-5.35L4.75 12l5.35-1.9L12 4.75Z',
)
const CLOCK_ICON = svg(dot(12, 12, 7.5, true), <path d="M12 7.75V12l3 2.25" />)
const REFRESH_ICON = p('M18.74 12A6.74 6.74 0 1 1 16.65 7.12', 'M16.88 4.1v3.25h-3.25')
const LOCK_ICON = svg(
  rect(5.75, 10.5, 12.5, 9, 2),
  <path d="M8.75 10.5V8a3.25 3.25 0 0 1 6.5 0v2.5" />,
  dot(12, 15, 1),
)
const SIGMA_ICON = p('M17.75 7.5V4.75H6.25L12.25 12l-6 7.25h11.5V16.5')
const LINE_CHART_ICON = p('M4.5 4.5v15h15', 'm7.5 15.5 3.5-4 2.7 2.5 4.3-5.5')
const box = (d?: string, rx = 1.5, x = 4.5, y = 4.5, w = 15, h = 15, dash?: string): ReactElement =>
  svg(rect(x, y, w, h, rx, dash), d && <path d={d} />)

/// Icons keyed by the legacy glyph strings, so ribbon call sites stay unchanged.
export const RIBBON_GLYPH_ICONS: Record<string, ReactElement> = {
  // alignment / rows / columns
  '≡': p('M4.75 4.75h14.5M4.75 9.5h9.5M4.75 14.25h14.5M4.75 19h9.5'),
  '≣': p('M4.75 4.75h14.5M7.25 9.5h9.5M4.75 14.25h14.5M7.25 19h9.5'),
  '☰': p('M4.75 4.75h14.5M9.75 9.5h9.5M4.75 14.25h14.5M9.75 19h9.5'),
  '⤒': p('M5 4.75h14', 'M12 19.25V9.5M8.5 13 12 9.5l3.5 3.5'),
  '⤓': p('M5 19.25h14', 'M12 4.75v9.75M8.5 11l3.5 3.5 3.5-3.5'),
  '↩': p('M4.75 5.75h14.5', 'M4.75 11.25h10.25a3 3 0 0 1 0 6h-3.25', 'M14 15 11.75 17.25 14 19.5'),
  '⇤': p('M5 5v14', 'M19 12H9.5M13 8.5 9.5 12l3.5 3.5'),
  '⇥': p('M19 5v14', 'M5 12h9.5M11 8.5 14.5 12 11 15.5'),
  // mini chart-type grid
  '▮▬': p('M4.5 19.5h15', 'M8 19.5V12M12.5 19.5V8.5M17 19.5V15'),
  '📈': LINE_CHART_ICON,
  '◪': p('M4.75 19.25V13.5l5.5-6 4 5.5 5-4.25v10.5H4.75Z'),
  '◔': svg(dot(12, 12, 7.5, true), <path d="M12 12V4.5M12 12l6.75 3.25" />),
  '∴': svg(
    <path d="M4.5 4.5v15h15" />,
    ...(
      [
        [9, 15],
        [12, 9.5],
        [16, 12.5],
        [18, 7],
      ] as const
    ).map(([cx, cy], i) => <circle key={i} cx={cx} cy={cy} r="0.5" fill="currentColor" />),
  ),
  '✳': p(
    'M12 4.25 18.75 8.1v7.8L12 19.75 5.25 15.9V8.1L12 4.25Z',
    'M12 12V4.25M12 12l6.75 3.9M12 12l-6.75 3.9',
  ),
  '◍': svg(dot(12, 12, 7.25, true), dot(12, 12, 3, true)),
  '𝄜': p('M4.5 19.5h15', 'M7 19.5v-5.5M11 19.5V10', 'm5 8.5 4.5-3.25L14 8l5-3.75'),
  // clipboard
  '📋': svg(
    <path d="M 8.14 18.16 H 5.89 C 4.85 18.16 4 17.31 4 16.26 V 6.79 C 4 5.74 4.85 4.89 5.89 4.89 H 7.32 M 17.26 7.74 V 6.79 C 17.26 5.74 16.41 4.89 15.37 4.89 H 13.95" />,
    rect(7.79, 3, 5.68, 2.84, 0.95),
    <path d="M 18.21 7.74 H 9.68 C 8.64 7.74 7.79 8.59 7.79 9.63 V 19.11 C 7.79 20.15 8.64 21 9.68 21 H 15.49 L 20.11 16.03 V 9.63 C 20.11 8.59 19.26 7.74 18.21 7.74 Z" />,
    <path d="M 10.63 11.05 H 17.26 M 10.63 14.37 H 14.42" />,
    <path d="M 15.37 21 V 16.74 C 15.37 16.21 15.79 15.79 16.32 15.79 H 20.11" />,
  ),
  '📑': svg(
    <path d="M 14.99 5.02 H 16.98 C 18.09 5.02 18.98 5.92 18.98 7.04 L 18.88 19.02 C 18.87 20.11 17.98 21 16.88 21 H 6.88 C 5.77 21 4.87 20.09 4.88 18.98 L 4.98 7 C 4.98 5.91 5.88 5.02 6.98 5.02 H 8.99" />,
    rect(9.16, 3.5, 5.68, 2.84, 0.95),
    <path d="M 8 10 H 16 M 8 13.5 H 16 M 8 17 H 13" />,
  ),
  '✂': svg(
    <path d="M 7.91 19.27 L 8.92 17.57 L 16.98 3.59 M 7.02 3.5 L 15.08 17.47 L 16.09 19.27" />,
    dot(5.83, 18.13, 2.37, true),
    dot(18.17, 18.13, 2.37, true),
  ),
  '⧉': box('M 14.5 4 H 7 C 5.34 4 4 5.34 4 7 V 14.5', 3, 7, 7, 14, 14),
  '🖌': svg(
    rect(10.65, 4.05, 2.7, 5.1, 1.35),
    rect(4.5, 9.15, 15, 10.8, 1.5),
    <path d="M 4.5 13.35 H 19.5 M 9.3 16.35 V 18.15 M 14.7 16.35 V 18.15" />,
  ),
  // find / filter
  '🔍': svg(dot(10.5, 10.5, 6, true), <path d="m15 15 4.5 4.5" />),
  '▽': p('M 4.17 4.71 h 15.66 l -5.94 6.8 v 7.45 l -3.78 -2.38 v -5.08 l -5.94 -6.8 Z'),
  '⊘': p('M4 5.25h11.5l-4.35 5v5.4l-2.8-1.75v-3.65L4 5.25Z', 'm15.75 14.75 4.5 4.5m0-4.5-4.5 4.5'),
  '⌖': svg(dot(12, 12, 5.75, true), <path d="M12 4.5v2.5M12 17v2.5M4.5 12H7M17 12h2.5" />),
  // comments / review
  '🗨': p(
    'M 4.51 4.87 h 14.99 v 10.22 h -8.18 L 7.23 19.18 v -4.09 h -2.73 z',
    'M 7.91 8.28 h 8.18 M 7.91 11.68 h 5.45',
  ),
  '🗑': p(
    'M 5.48 7.05 h 13.05',
    'M 9.75 7.05 v -0.9 a 1.35 1.35 0 0 1 1.35 -1.35 h 1.8 a 1.35 1.35 0 0 1 1.35 1.35 v 0.9',
    'm 6.82 7.05 0.81 11.03 a 1.8 1.8 0 0 0 1.8 1.67 h 5.13 a 1.8 1.8 0 0 0 1.8 -1.66 l 0.81 -11.02',
    'M 10.2 10.65 v 5.4 M 13.8 10.65 v 5.4',
  ),
  '✓': p('m4.75 13.75 4.75 5L19.25 5.75'),
  '☑': box('m8.5 12.5 2.5 2.5 4.75-5.5', 2, 4.75, 4.75, 14.5, 14.5),
  '⚠': svg(
    <path d="M10.7 5.75 4.6 16.5a1.5 1.5 0 0 0 1.3 2.25h12.2a1.5 1.5 0 0 0 1.3-2.25L13.3 5.75a1.5 1.5 0 0 0-2.6 0ZM12 9.75v3.75" />,
    dot(12, 16.15, 0.4),
  ),
  '❔': svg(
    <path d="M 9.36 9.27 A 2.64 2.64 0 0 1 12 6.72 c 1.46 0 2.64 1.1 2.64 2.55 0 0.97 -0.53 1.58 -1.32 2.2 -0.79 0.62 -1.32 1.1 -1.32 2.11 v 0.4" />,
    dot(12, 16.84, 0.44),
    dot(12, 12, 7.26, true),
  ),
  '👓': svg(
    dot(7.25, 14.25, 3.25, true),
    dot(16.75, 14.25, 3.25, true),
    <path d="M10.5 13.75a1.5 1.5 0 0 1 3 0M4 14.25c0-2.1.5-4.5 1.5-6.5M20 14.25c0-2.1-.5-4.5-1.5-6.5" />,
  ),
  // charts / analysis
  '📊': p('M4.5 19.5h15', 'M8 19.5V9.5M12.5 19.5V4.75M17 19.5V12.5'),
  '🗠': LINE_CHART_ICON,
  '〜': p('m4.5 19 5-7.5 3.5 3.5 6.5-9', 'M15.25 6h4.25v4.25'),
  '✧': SPARKLE_ICON,
  '∑': SIGMA_ICON,
  Σ: SIGMA_ICON,
  '🧮': svg(
    rect(6.08, 4.49, 11.83, 15.02, 1.82),
    <path d="M 8.59 7.22 h 6.83 v 2.73 h -6.82 z" />,
    ...[9.04, 12, 14.96].flatMap((cx) =>
      [13.14, 16.32].map((cy) => (
        <circle key={`${cx}-${cy}`} cx={cx} cy={cy} r="0.36" fill="currentColor" stroke="none" />
      )),
    ),
  ),
  // grids / tables / layout
  '▦': box('M4.5 9.5h15M4.5 14.5h15M9.5 4.5v15M14.5 4.5v15'),
  '⊞': box('M4.5 9.5h15M10.5 9.5v10'),
  '▤': box('M4.5 9.5h15M4.5 14.5h15'),
  '⊟': box('M8.75 12h6.5', 2, 4.75, 4.75, 14.5, 14.5),
  '⊕': svg(dot(12, 12, 7.25, true), <path d="M12 8.5v7M8.5 12h7" />),
  '⊙': svg(dot(12, 12, 7.25, true), dot(12, 12, 1.9)),
  '⿴': svg(rect(4.5, 4.5, 15, 15, 1.5), rect(8.25, 8.25, 7.5, 7.5, 0.75)),
  '⤢': svg(rect(4.75, 4.75, 8.75, 12, 1.5), rect(9, 13.5, 10.25, 5.75, 1.5)),
  '▭': box(undefined, 1.5, 6.75, 4.5, 10.5, 15),
  '⬚': box(undefined, 1, 5, 5, 14, 14, '3 2.7'),
  '┆': svg(
    <path d="M6.5 8.75v-2.5a1.5 1.5 0 0 1 1.5-1.5h8a1.5 1.5 0 0 1 1.5 1.5v2.5M6.5 15.25v2.5a1.5 1.5 0 0 0 1.5 1.5h8a1.5 1.5 0 0 0 1.5-1.5v-2.5" />,
    <path d="M4.75 12h14.5" strokeDasharray="2.5 2.5" />,
  ),
  '❄': p(
    'M 12 4.64 v 14.72 M 5.62 8.32 l 12.75 7.36 M 18.38 8.32 5.62 15.68',
    'm 9.7 6.39 2.3 1.84 2.3 -1.84 M 9.7 17.61 l 2.3 -1.84 2.3 1.84',
  ),
  // media / objects
  '🎨': svg(
    <path d="M12 4.5c-4.7 0-8.5 3.4-8.5 7.5s3.8 7.5 8.5 7.5c1.05 0 1.9-.85 1.9-1.9 0-.5-.2-.95-.5-1.3-.3-.35-.5-.8-.5-1.25 0-1.05.85-1.9 1.9-1.9h2.2c2 0 3.5-1.5 3.5-3.4C20.5 7.2 16.7 4.5 12 4.5Z" />,
    dot(8.1, 10.1, 0.5),
    dot(11.6, 8.1, 0.5),
    dot(15.4, 9.3, 0.5),
  ),
  '🖼': svg(
    rect(3.9, 4.98, 16.2, 14.04, 2.16),
    dot(8.76, 9.57, 1.51, true),
    <path d="m 4.44 16.86 4.21 -4.21 3.51 3.51 3.62 -3.62 3.78 3.78" />,
  ),
  '◇': svg(rect(4.75, 4.75, 9.5, 9.5, 1.5), dot(15, 15, 4.25, true)),
  '🔗': p(
    'M 9.6 16 H 8 A 4 4 0 0 1 8 8 h 1.6',
    'M 14.4 8 h 1.6 a 4 4 0 1 1 0 8 h -1.6',
    'M 9 12 h 6',
  ),
  '🗎': p(
    'M 13.37 4.49 H 7.68 c -0.76 0 -1.36 0.61 -1.36 1.37 v 12.29 c 0 0.76 0.61 1.37 1.37 1.37 h 8.65 c 0.76 0 1.37 -0.61 1.37 -1.36 V 8.82 L 13.37 4.49 Z',
    'M 13.37 4.49 V 8.82 h 4.32',
  ),
  '🗒': p(
    'M 13.37 4.49 H 7.68 c -0.76 0 -1.36 0.61 -1.36 1.37 v 12.29 c 0 0.76 0.61 1.37 1.37 1.37 h 8.65 c 0.76 0 1.37 -0.61 1.37 -1.36 V 8.82 L 13.37 4.49 Z',
    'M 13.37 4.49 V 8.82 h 4.32',
    'M 9.27 12.46 h 5.46 M 9.27 15.19 h 3.64',
  ),
  '🏷': svg(
    <path d="M12.6 4.75H7a2.25 2.25 0 0 0-2.25 2.25v5.6c0 .6.24 1.17.66 1.59l5.9 5.9a2.25 2.25 0 0 0 3.18 0l4.86-4.86a2.25 2.25 0 0 0 0-3.18l-5.9-5.9a2.25 2.25 0 0 0-1.59-.66Z" />,
    dot(9, 9, 1.2, true),
  ),
  '🔒': LOCK_ICON,
  '🔐': LOCK_ICON,
  '⚡': p('M13 4.25 6.5 13.25h4.5L11 19.75l6.5-9h-4.5L13 4.25Z'),
  '🕘': CLOCK_ICON,
  '🕐': CLOCK_ICON,
  '🕒': CLOCK_ICON,
  '⟳': REFRESH_ICON,
  '↻': REFRESH_ICON,
  '✕': p('m6 6 12 12M18 6 6 18'),
  // sort / move
  '↓': p('M8 5v13.5M4.75 15.25 8 18.5l3.25-3.25', 'M13.5 6.5h6M13.5 10.5h4.5M13.5 14.5h3'),
  '↑': p('M8 19V5.5M4.75 8.75 8 5.5l3.25 3.25', 'M13.5 9.5h3M13.5 13.5h4.5M13.5 17.5h6'),
  '⇄': p('M4.75 8.25h14.5M16 5l3.25 3.25L16 11.5', 'M19.25 15.75H4.75M8 12.5l-3.25 3.25L8 19'),
  '⇅': p(
    'M8.5 19V5.5M5.25 8.75 8.5 5.5l3.25 3.25',
    'M15.5 5v13.5M12.25 15.25l3.25 3.25L18.75 15.25',
  ),
  '⇶': p(
    'M 5.48 7.05 h 10.35 M 13.35 4.57 l 2.93 2.48 -2.92 2.48',
    'M 5.48 12 h 10.35 M 13.35 9.53 16.28 12 l -2.92 2.48',
    'M 5.48 16.95 h 10.35 M 13.35 14.48 l 2.93 2.48 -2.92 2.48',
  ),
  // text & windows
  A: p('M5.75 7V4.75h12.5V7M12 4.75v14.5M9.5 19.25h5'),
  '▥': box('M9.5 4.5v15M14.5 4.5v15'),
  // editing arrows
  '⌫': p(
    'M9.25 5.5h9a1.5 1.5 0 0 1 1.5 1.5v10a1.5 1.5 0 0 1-1.5 1.5h-9L4.25 12l5-6.5Z',
    'm11.75 9.75 4.5 4.5m0-4.5-4.5 4.5',
  ),
  '⇢': svg(
    <path d="M4.75 12h11.5" strokeDasharray="2.5 2.5" />,
    <path d="M15.5 8.25 19.25 12l-3.75 3.75" />,
  ),
  '⇠': svg(
    <path d="M19.25 12H7.75" strokeDasharray="2.5 2.5" />,
    <path d="M8.5 8.25 4.75 12l3.75 3.75" />,
  ),
  '→': p('M4.75 12h14.5M15.5 8.25 19.25 12l-3.75 3.75'),
  '←': p('M19.25 12H4.75M8.5 8.25 4.75 12l3.75 3.75'),
  '↔': p('M4.75 12h14.5M8 8.75 4.75 12 8 15.25M16 8.75 19.25 12 16 15.25'),
  '↕': p('M12 4.75v14.5M8.75 8 12 4.75 15.25 8M8.75 16 12 19.25 15.25 16'),
  'A↑': p('M3.25 19 8.5 5.25 13.75 19M5.1 14.25h6.8', 'M18 17.5V6.75M14.9 9.85 18 6.75l3.1 3.1'),
  'A↓': p('M3.25 19 8.5 5.25 13.75 19M5.1 14.25h6.8', 'M18 6.75V17.5M14.9 14.4l3.1 3.1 3.1-3.1'),
  // home formatting
  '⊡': box('M12 4.5v15M4.5 12h15', 1.5, 4.5, 4.5, 15, 15, '2.6 2.3'),
  '◧': p(
    'M11.25 4.75 4.6 11.4a1.5 1.5 0 0 0 0 2.1l4.9 4.9a1.5 1.5 0 0 0 2.1 0l6.65-6.65z',
    'M19.4 13.9c.75 1 1.15 1.85 1.15 2.5a1.45 1.45 0 0 1-2.9 0c0-.65.4-1.5 1.15-2.5Z',
  ),
  '∅': box('m6.5 17.5 11-11', 2, 4.75, 4.75, 14.5, 14.5),
  '⇔': box(
    'M8 12h8M10.25 9.75 8 12l2.25 2.25M13.75 9.75 16 12l-2.25 2.25',
    1.5,
    4.5,
    4.75,
    15,
    14.5,
  ),
  '⤴': svg(
    <text
      x="2.5"
      y="17.5"
      fontSize="12"
      fill="currentColor"
      stroke="none"
      fontFamily="Segoe UI, sans-serif"
    >
      ab
    </text>,
    <path d="m15.75 11.75 5.25-5.25M17.25 6.5H21v3.75" />,
  ),
}
