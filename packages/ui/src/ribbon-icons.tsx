/**
 * Shared suite ribbon SVG icons following the 16x16 grid / `pinnedStroke`
 * contract used across docs, markdown, html, slides, and other office apps.
 * Eliminates cross-app relative imports (e.g. `../../../../docs/.../icons`).
 */
import type { ReactNode } from 'react'
import type { IconProps } from './icons'

/**
 * Compute stroke width in viewBox units so rendered stroke stays optically
 * constant (~1.5px at 20px+, ~1.25px at 13-19px, ~1.1px below).
 */
export function pinnedStroke(size: number, grid: 16 | 24 = 16, paint?: number): number {
  const painted = paint ?? (size >= 20 ? 1.5 : size >= 13 ? 1.25 : 1.1)
  return (painted * grid) / size
}

export function RibbonIconSvg({
  size = 20,
  paint,
  children,
}: IconProps & { paint?: number; children: ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={pinnedStroke(size, 16, paint)}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      {children}
    </svg>
  )
}

/* ---- File & History ---- */

export function IconSave(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M3 2.5h8.2l2.3 2.3V13a.8.8 0 0 1-.8.8H3.3a.8.8 0 0 1-.8-.8V3.3a.8.8 0 0 1 .5-.8z" />
      <path d="M5 2.5v3.5h5.5V2.5M4.8 13.8V9.5h6.4v4.3" />
    </RibbonIconSvg>
  )
}

export function IconUndo(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M3.2 6.5h6.6a3.4 3.4 0 1 1 0 6.8H6.5" />
      <path d="M5.8 3.8 3.1 6.5l2.7 2.7" />
    </RibbonIconSvg>
  )
}

export function IconRedo(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M12.8 6.5H6.2a3.4 3.4 0 1 0 0 6.8h3.3" />
      <path d="M10.2 3.8 12.9 6.5l-2.7 2.7" />
    </RibbonIconSvg>
  )
}

export function IconCut(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <circle cx="4.5" cy="11.5" r="1.8" />
      <circle cx="11.5" cy="11.5" r="1.8" />
      <path d="M5.7 10.1 11.5 3M10.3 10.1 4.5 3" />
    </RibbonIconSvg>
  )
}

export function IconPaste(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <rect x="3" y="3.5" width="10" height="10.5" rx="1.2" />
      <path d="M5.8 3.5V2.3h4.4v1.2M5.5 7.5h5M5.5 10.2h3.6" />
    </RibbonIconSvg>
  )
}

export function IconFormatPainter(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <rect x="3" y="2.5" width="8.5" height="3.5" rx="0.8" />
      <path d="M11.5 4.2H13v3H8v1.6M7 8.8h2v4.7H7z" />
    </RibbonIconSvg>
  )
}

export function IconPrint(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M4.5 6V2.5h7V6" />
      <rect x="2.3" y="6" width="11.4" height="5" rx="1" />
      <path d="M4.5 9.5h7v4h-7z" />
    </RibbonIconSvg>
  )
}

export function IconGear(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <circle cx="8" cy="8" r="2.2" />
      <path d="M8 2.2v1.4M8 12.4v1.4M2.2 8h1.4M12.4 8h1.4M3.9 3.9l1 1M11.1 11.1l1 1M12.1 3.9l-1 1M4.9 11.1l-1 1" />
    </RibbonIconSvg>
  )
}

export function IconLock(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <rect x="3.2" y="7" width="9.6" height="6.6" rx="1.2" />
      <path d="M5.4 7V5.2a2.6 2.6 0 1 1 5.2 0V7" />
    </RibbonIconSvg>
  )
}

/* ---- Paragraph & Text ---- */

export function IconBullets(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <circle cx="3.66" cy="4.31" r="0.87" fill="currentColor" stroke="none" />
      <circle cx="3.66" cy="8.21" r="0.87" fill="currentColor" stroke="none" />
      <circle cx="3.66" cy="12.11" r="0.87" fill="currentColor" stroke="none" />
      <path d="M 6.42 4.31 h 6.32 M 6.42 8.21 h 6.32 M 6.42 12.11 h 6.32" />
    </RibbonIconSvg>
  )
}

export function IconNumbered(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M2.6 3.5h1.2v2.4M2.6 8.3h1.6l-1.6 1.6h1.6M2.6 12.3h1.5v1.6H2.6" />
      <path d="M6.5 4.2h6.8M6.5 8.5h6.8M6.5 12.8h6.8" />
    </RibbonIconSvg>
  )
}

export function IconIndentDec(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M 3.02 3.44 h 9.96 M 8 6.17 h 4.98 M 8 8.41 h 4.98 M 8 10.66 h 4.98 M 3.02 12.98 h 9.96" />
      <path d="M 5.68 6.17 3.19 8.41 l 2.49 2.24 z" fill="currentColor" stroke="none" />
    </RibbonIconSvg>
  )
}

export function IconIndentInc(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M 3.02 3.44 h 9.96 M 8 6.17 h 4.98 M 8 8.41 h 4.98 M 8 10.66 h 4.98 M 3.02 12.98 h 9.96" />
      <path d="M 3.19 6.17 l 2.49 2.24 -2.49 2.24 z" fill="currentColor" stroke="none" />
    </RibbonIconSvg>
  )
}

export function IconAlignLeft(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M 3.02 3.44 h 9.96 M 3.02 6.62 h 6.64 M 3.02 9.8 h 9.96 M 3.02 12.98 h 6.64" />
    </RibbonIconSvg>
  )
}

export function IconAlignCenter(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M 3.02 3.44 h 9.96 M 4.68 6.62 h 6.64 M 3.02 9.8 h 9.96 M 4.68 12.98 h 6.64" />
    </RibbonIconSvg>
  )
}

export function IconAlignRight(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M 3.02 3.44 h 9.96 M 6.34 6.62 h 6.64 M 3.02 9.8 h 9.96 M 6.34 12.98 h 6.64" />
    </RibbonIconSvg>
  )
}

export function IconAlignJustify(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M 3.02 3.44 h 9.96 M 3.02 6.62 h 9.96 M 3.02 9.8 h 9.96 M 3.02 12.98 h 9.96" />
    </RibbonIconSvg>
  )
}

export function IconLineSpacing(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M 8 3.44 h 4.92 M 8 6.62 h 4.92 M 8 9.8 h 4.92 M 8 12.98 h 4.92" />
      <path d="M 4.31 3.75 v 8.9 M 2.92 5.39 l 1.39 -1.64 1.39 1.64 M 2.92 11.01 l 1.39 1.64 1.39 -1.64" />
    </RibbonIconSvg>
  )
}

export function IconPilcrow(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M8.5 3v10M11 3v10M8.5 3H6.4a2.6 2.6 0 1 0 0 5.2h2.1" />
    </RibbonIconSvg>
  )
}

export function IconClearFormat(props: IconProps) {
  return (
    <RibbonIconSvg {...props} paint={1.4}>
      <path d="M1.98 12.5 5.22 4l3.25 8.5M3.1 9.56h4.24" />
      <path d="M 2.45 5.9 l 1.2 -1.2" />
      <g transform="rotate(45 11.55 11.05)">
        <rect x="8.95" y="9.15" width="5.2" height="3.8" rx="0.55" />
        <path d="M 10.5 9.15 v 3.8" />
      </g>
    </RibbonIconSvg>
  )
}

export function IconSpellcheck(props: IconProps) {
  return (
    <RibbonIconSvg {...props} paint={1.4}>
      <path d="M2.8 9.5 5.2 3.2l2.4 6.3M3.6 7.5h3.2" />
      <path d="M8.4 11.2 10.2 13l3.4-3.8" />
    </RibbonIconSvg>
  )
}

/* ---- Insert & Image Tools ---- */

export function IconLink(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M6.5 9.5 9.5 6.5" />
      <path d="M8.8 4.4l1.1-1.1a2.6 2.6 0 0 1 3.7 3.7l-1.1 1.1M7.2 11.6l-1.1 1.1a2.6 2.6 0 0 1-3.7-3.7l1.1-1.1" />
    </RibbonIconSvg>
  )
}

export function IconCrop(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M4.5 2v9.5H14M2 4.5h9.5V14" />
    </RibbonIconSvg>
  )
}

export function IconFlipH(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M8 2.5v11" />
      <path d="M6 4.5 2.5 11.5H6zM10 4.5 13.5 11.5H10z" />
    </RibbonIconSvg>
  )
}

export function IconFlipV(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M2.5 8h11" />
      <path d="M4.5 6 11.5 2.5V6zM4.5 10 11.5 13.5V10z" />
    </RibbonIconSvg>
  )
}

export function IconRotateLeft(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M4 5.5A5 5 0 1 1 3.2 9.5" />
      <path d="M4 2.8v2.8h2.8" />
    </RibbonIconSvg>
  )
}

export function IconRotateRight(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M12 5.5A5 5 0 1 0 12.8 9.5" />
      <path d="M12 2.8v2.8H9.2" />
    </RibbonIconSvg>
  )
}

export function IconRemoveBg(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <rect x="2.5" y="2.5" width="11" height="11" rx="1.2" strokeDasharray="2 1.6" />
      <circle cx="8" cy="6.6" r="2" />
      <path d="M4.8 12.2a3.2 3.2 0 0 1 6.4 0" />
    </RibbonIconSvg>
  )
}

export function IconReplacePicture(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <rect x="2.5" y="4" width="9" height="7.5" rx="1" />
      <path d="M3 10.2 5.4 7.8l2 2 1.5-1.5 2 1.9" />
      <path d="M11 2.2h2.8V5M13.8 2.2 11 5" />
    </RibbonIconSvg>
  )
}

export function IconPalette(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M8 2.4a5.6 5.6 0 1 0 0 11.2h.8a1.4 1.4 0 0 0 1-2.4 1.3 1.3 0 0 1 .9-2.2H12a1.6 1.6 0 0 0 1.6-1.6A5.2 5.2 0 0 0 8 2.4z" />
      <circle cx="5.5" cy="7" r="0.7" fill="currentColor" stroke="none" />
      <circle cx="7.5" cy="5.2" r="0.7" fill="currentColor" stroke="none" />
      <circle cx="10.2" cy="5.8" r="0.7" fill="currentColor" stroke="none" />
    </RibbonIconSvg>
  )
}

export function IconComment(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M2.5 3.5h11v7.5H6.8L3.8 13.5V11H2.5z" />
      <path d="M5 6.3h6M5 8.5h4" />
    </RibbonIconSvg>
  )
}

export function IconShapes(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <circle cx="5.6" cy="5.8" r="2.8" />
      <rect x="7.8" y="7.8" width="5.4" height="5.4" rx="0.8" />
    </RibbonIconSvg>
  )
}

export function IconChart(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M2.5 13h11M4.2 13V8.2M8 13V4.5M11.8 13V6.8" />
    </RibbonIconSvg>
  )
}

export function IconEquation(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M3.8 3.2h8.4L7.8 8l4.4 4.8H3.8" />
    </RibbonIconSvg>
  )
}

/* ---- View, Theme & AI ---- */

export function IconOutlineView(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <rect x="2.3" y="2.8" width="11.4" height="10.4" rx="1.2" />
      <path d="M6 2.8v10.4M3.7 5.5h1M3.7 8h1M3.7 10.5h1" />
    </RibbonIconSvg>
  )
}

export function IconZoomIn(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <circle cx="7" cy="7" r="4.3" />
      <path d="M10.2 10.2 13.5 13.5M7 5.2v3.6M5.2 7h3.6" />
    </RibbonIconSvg>
  )
}

export function IconZoomOut(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <circle cx="7" cy="7" r="4.3" />
      <path d="M10.2 10.2 13.5 13.5M5.2 7h3.6" />
    </RibbonIconSvg>
  )
}

export function IconZoom100(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <rect x="2.4" y="3.4" width="11.2" height="9.2" rx="1.2" />
      <path d="M5 6v4M8 6v4M11 6v4" />
    </RibbonIconSvg>
  )
}

export function IconMoon(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M12.5 9.6A5.2 5.2 0 1 1 6.4 3.5a4.1 4.1 0 0 0 6.1 6.1z" />
    </RibbonIconSvg>
  )
}

export function IconTheme(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <circle cx="8" cy="8" r="5.4" />
      <path d="M8 2.6v10.8A5.4 5.4 0 0 0 8 2.6z" fill="currentColor" stroke="none" />
    </RibbonIconSvg>
  )
}

export function IconWand(props: IconProps) {
  return (
    <RibbonIconSvg {...props}>
      <path d="M3 13 10.5 5.5M10.5 3v1.6M10.5 8.4V10M7.8 5.5H6.2M13.2 5.5h-1.6" />
    </RibbonIconSvg>
  )
}
