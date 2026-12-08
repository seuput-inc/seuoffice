import type { ReactNode } from 'react'

export interface IconProps {
  size?: number
}

function Svg({ size = 16, children }: IconProps & { children: ReactNode }) {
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
      {children}
    </svg>
  )
}

export function IconSend(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.2 8 13.8 2.6 11 13.4 7.6 9.6z" strokeLinejoin="round" />
      <path d="M7.6 9.6 13.8 2.6" />
    </Svg>
  )
}

export function IconStop(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="4" y="4" width="8" height="8" rx="1.5" fill="currentColor" stroke="none" />
    </Svg>
  )
}

/** return/enter arrow (↵) for the icon-only send button */
export function IconEnter(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M13 3.5v4a2.5 2.5 0 0 1-2.5 2.5H3.5" />
      <path d="M6.5 7 3.5 10l3 3" />
    </Svg>
  )
}

/** pencil for the queued-message edit action */
export function IconPencil(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M9.3 3.2l3.5 3.5L6 13.5l-4 .5.5-4z" strokeLinejoin="round" />
      <path d="M8.2 4.3l3.5 3.5" />
    </Svg>
  )
}

/** trash can for the queued-message remove action */
export function IconTrash(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M3 4.5h10" />
      <path d="M6.5 4.5V3h3v1.5" />
      <path d="M4.5 4.5l.6 8.2a1 1 0 0 0 1 .8h3.8a1 1 0 0 0 1-.8l.6-8.2" strokeLinejoin="round" />
      <path d="M6.7 7v3.8M9.3 7v3.8" />
    </Svg>
  )
}

/** broom for the clear-queue action */
export function IconBroom(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M13.6 2.4L8.5 7.5" />
      <path d="M6.2 5.2l4.6 4.6" strokeLinejoin="round" />
      <path d="M7.8 8.4L4 12.2c-.8-.2-1.6-1-1.8-1.8L6 6.6z" strokeLinejoin="round" />
      <path d="M3.2 13.6c1.2.4 2.4.4 3.4-.1" />
    </Svg>
  )
}

/** chevron down for the queue strip's expand toggle */
export function IconChevronDown(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M4 6l4 4 4-4" strokeLinejoin="round" />
    </Svg>
  )
}

/** two bars: hold the queue where it is */
export function IconPause(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M6 4v8" />
      <path d="M10 4v8" />
    </Svg>
  )
}

/** triangle: let the queue run again */
export function IconPlay(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M5.5 3.5l7 4.5-7 4.5z" strokeLinejoin="round" />
    </Svg>
  )
}

/** close / dismiss / remove */
export function IconClose(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M4 4l8 8M12 4l-8 8" />
    </Svg>
  )
}

/** move up, previous item */
export function IconArrowUp(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 13V3M4 7l4-4 4 4" strokeLinejoin="round" />
    </Svg>
  )
}

/** move down, next item */
export function IconArrowDown(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 3v10M4 9l4 4 4-4" strokeLinejoin="round" />
    </Svg>
  )
}

/** back */
export function IconArrowLeft(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M13 8H3M7 4L3 8l4 4" strokeLinejoin="round" />
    </Svg>
  )
}

/** chosen, done */
export function IconCheck(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M3.5 8.5l3 3 6-7" strokeLinejoin="round" />
    </Svg>
  )
}

/** previous page */
export function IconChevronLeft(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M10 4L6 8l4 4" strokeLinejoin="round" />
    </Svg>
  )
}

/** next page */
export function IconChevronRight(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M6 4l4 4-4 4" strokeLinejoin="round" />
    </Svg>
  )
}

/** a table was added */
export function IconTable(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.5" y="3.5" width="11" height="9" rx="1" />
      <path d="M2.5 7.5h11M7 3.5v9" />
    </Svg>
  )
}

/** a picture was added */
export function IconPicture(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.5" y="3.5" width="11" height="9" rx="1" />
      <path d="M3 11l3-3 2.5 2.5 2-2 2.5 2.5" strokeLinejoin="round" />
    </Svg>
  )
}

/* ---- Additive shared AI panel, step timeline, mind-map & chrome icons ---- */

/** new chat / compose bubble */
export function IconNewChat(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M12.5 8.5v3a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 11.5v-7A1.5 1.5 0 0 1 4 3h3.5" />
      <path d="M11.2 2.6l2.2 2.2-5 5-2.5.4.4-2.5z" strokeLinejoin="round" />
    </Svg>
  )
}

/** collapse side panel */
export function IconSidebarCollapse(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2" y="2.5" width="12" height="11" rx="1.5" />
      <path d="M10 2.5v11" />
      <path d="M6.5 6l2 2-2 2" strokeLinejoin="round" />
    </Svg>
  )
}

/** copy to clipboard */
export function IconCopy(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="5.5" y="5.5" width="8" height="8" rx="1.2" />
      <path d="M10.5 5.5V3.7A1.2 1.2 0 0 0 9.3 2.5H3.7A1.2 1.2 0 0 0 2.5 3.7v5.6a1.2 1.2 0 0 0 1.2 1.2h1.8" />
    </Svg>
  )
}

/** regenerate / refresh reply */
export function IconRegenerate(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M13 8a5 5 0 1 1-1.4-3.5L13 6" strokeLinejoin="round" />
      <path d="M13 2.8V6H9.8" strokeLinejoin="round" />
    </Svg>
  )
}

/** undo / rollback turn snapshot */
export function IconRollback(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M3.5 6.5h6.2a3.3 3.3 0 1 1 0 6.6H6.5" strokeLinejoin="round" />
      <path d="M6 4 3.5 6.5 6 9" strokeLinejoin="round" />
    </Svg>
  )
}

/** clock / version history */
export function IconClock(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="5.5" />
      <path d="M8 5v3.2l2.2 1.3" strokeLinejoin="round" />
    </Svg>
  )
}

/** four-point sparkle for Ask-AI trigger and AI actions */
export function IconSparkle(props: IconProps) {
  return (
    <Svg {...props}>
      <path
        d="M8 2l1.3 4.2L13.5 7.5 9.3 8.8 8 13 6.7 8.8 2.5 7.5 6.7 6.2z"
        strokeLinejoin="round"
      />
    </Svg>
  )
}

/** plus / add */
export function IconPlus(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 3v10M3 8h10" />
    </Svg>
  )
}

/** hourglass for running tool step */
export function IconStepRunning(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M4.5 2.5h7M4.5 13.5h7" />
      <path
        d="M5.2 2.5v2.2c0 1.4 2.8 2.4 2.8 3.3s-2.8 1.9-2.8 3.3v2.2M10.8 2.5v2.2c0 1.4-2.8 2.4-2.8 3.3s2.8 1.9 2.8 3.3v2.2"
        strokeLinejoin="round"
      />
    </Svg>
  )
}

/** check inside circle for completed tool step */
export function IconStepDone(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="5.8" />
      <path d="M5.4 8.2l1.8 1.8 3.5-3.8" strokeLinejoin="round" />
    </Svg>
  )
}

/** x inside circle for failed tool step */
export function IconStepError(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="5.8" />
      <path d="M5.8 5.8l4.4 4.4M10.2 5.8l-4.4 4.4" />
    </Svg>
  )
}

/** mind-map top-down tree layout glyph */
export function IconMindMapTopDown(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 4.2v2.8M8 7H4.4v2.4M8 7h3.6v2.4" strokeLinejoin="round" />
      <circle cx="8" cy="3" r="1.2" />
      <circle cx="4.4" cy="10.8" r="1.2" />
      <circle cx="11.6" cy="10.8" r="1.2" />
    </Svg>
  )
}

/** mind-map left-right tree layout glyph */
export function IconMindMapLeftRight(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 8H3.4M8 8h4.6" />
      <circle cx="8" cy="8" r="1.2" />
      <circle cx="2.2" cy="8" r="1.2" />
      <circle cx="13.8" cy="8" r="1.2" />
    </Svg>
  )
}

/** download / raster export */
export function IconDownload(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 2.5v7M5.4 7l2.6 2.6L10.6 7" strokeLinejoin="round" />
      <path d="M3 10.8v1.7A1.2 1.2 0 0 0 4.2 13.7h7.6a1.2 1.2 0 0 0 1.2-1.2v-1.7" />
    </Svg>
  )
}

/** vector / SVG export glyph */
export function IconVectorExport(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="10.5" y="2.5" width="3" height="3" rx="0.7" />
      <rect x="2.5" y="10.5" width="3" height="3" rx="0.7" />
      <path d="M10.5 4H7.2A3.2 3.2 0 0 0 4 7.2v3.3" />
    </Svg>
  )
}

/** insert into document glyph */
export function IconDocInsert(props: IconProps) {
  return (
    <Svg {...props}>
      <path
        d="M8.8 2.5H5.2A1.2 1.2 0 0 0 4 3.7v8.6a1.2 1.2 0 0 0 1.2 1.2h5.6a1.2 1.2 0 0 0 1.2-1.2V5.7z"
        strokeLinejoin="round"
      />
      <path d="M8.8 2.5v3.2H12" strokeLinejoin="round" />
      <path d="M8 8v3.2M6.4 9.6h3.2" />
    </Svg>
  )
}

/** search / magnifying glass */
export function IconSearch(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="7" cy="7" r="4.3" />
      <path d="M10.2 10.2 13.5 13.5" />
    </Svg>
  )
}

/** visible / eye */
export function IconEye(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M1.8 8s2.3-4 6.2-4 6.2 4 6.2 4-2.3 4-6.2 4-6.2-4-6.2-4z" strokeLinejoin="round" />
      <circle cx="8" cy="8" r="1.8" />
    </Svg>
  )
}

/** hidden / eye-off */
export function IconEyeOff(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.2 2.2l11.6 11.6" />
      <path d="M6.4 4.2A6.5 6.5 0 0 1 8 4c3.9 0 6.2 4 6.2 4a10.4 10.4 0 0 1-2.1 2.5M4.1 5.6A10.2 10.2 0 0 0 1.8 8s2.3 4 6.2 4c1 0 1.9-.2 2.7-.6" />
    </Svg>
  )
}

/** warning / alert triangle */
export function IconAlert(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 2.4 13.8 13H2.2z" strokeLinejoin="round" />
      <path d="M8 6.3v3.2" />
      <circle cx="8" cy="11.2" r="0.6" fill="currentColor" stroke="none" />
    </Svg>
  )
}

/** small dropdown caret */
export function IconCaret(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M4.5 6.5 8 10l3.5-3.5" strokeLinejoin="round" />
    </Svg>
  )
}

/** open external link */
export function IconExternalLink(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M9.5 2.5h4v4M13.5 2.5 7.5 8.5" strokeLinejoin="round" />
      <path d="M12 9v3.3a1.2 1.2 0 0 1-1.2 1.2H3.7a1.2 1.2 0 0 1-1.2-1.2V5.2A1.2 1.2 0 0 1 3.7 4H7" />
    </Svg>
  )
}
