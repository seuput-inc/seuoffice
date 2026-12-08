/**
 * The memo panel's own column beside the document, and the top bar's button for it.
 *
 * The memo list used to share the AI dock, so opening it hid the AI panel. Like the
 * PDF editor's notes, it now has a column of its own between the AI dock and the
 * document: the two can be out at once, and the memo list stays next to the page
 * it points into. With the assistant on the right the column is the window's left
 * edge, still beside the document.
 *
 * The column is hidden, not unmounted, while closed: the memo editor's locks and the
 * list live in MemoPanel and must survive (MemoPanel.tsx). Its edge toward the
 * document resizes it; the width and the open state are remembered.
 */
import { useEffect, useRef, useState } from 'react'
import type { PointerEvent as ReactPointerEvent, ReactElement } from 'react'
import { MemoPanel, type MemoPanelProps } from './MemoPanel'
import {
  LEGACY_DOCK_MODE_KEY,
  MEMO_OPEN_KEY,
  MEMO_WIDTH_DEFAULT,
  MEMO_WIDTH_KEY,
  MEMO_WIDTH_MAX,
  MEMO_WIDTH_MIN,
  MemoToggle,
  clampMemoWidth,
  loadMemoWidth,
  memoPanelInitiallyOpen,
  rememberMemoPanelOpen,
} from './memo-shell'

export {
  LEGACY_DOCK_MODE_KEY,
  MEMO_OPEN_KEY,
  MEMO_WIDTH_DEFAULT,
  MEMO_WIDTH_KEY,
  MEMO_WIDTH_MAX,
  MEMO_WIDTH_MIN,
  MemoToggle,
  clampMemoWidth,
  loadMemoWidth,
  memoPanelInitiallyOpen,
  rememberMemoPanelOpen,
}

/** The memo panel in its own resizable column; `open` false hides the column but keeps the panel. */
export function MemoSide(props: MemoPanelProps): ReactElement {
  const { open } = props
  const [width, setWidth] = useState(() => clampMemoWidth(loadMemoWidth()))
  /** the width the user chose: a narrower window clamps what is shown, not this */
  const preferredRef = useRef(width)
  const [resizing, setResizing] = useState(false)
  const resizeCleanupRef = useRef<(() => void) | null>(null)

  // a narrower window shrinks the column; growing it back restores the chosen width
  useEffect(() => {
    const onResize = (): void => setWidth(clampMemoWidth(preferredRef.current))
    window.addEventListener('resize', onResize)
    return () => window.removeEventListener('resize', onResize)
  }, [])

  useEffect(() => () => resizeCleanupRef.current?.(), [])

  /** Drag the edge toward the document; the pointer is captured, so the editor's frame cannot take it. */
  const startResize = (e: ReactPointerEvent<HTMLDivElement>): void => {
    e.preventDefault()
    const resizer = e.currentTarget
    const startX = e.clientX
    const startW = width
    setResizing(true)
    document.body.style.cursor = 'col-resize'
    document.body.style.userSelect = 'none'
    const onMove = (ev: PointerEvent): void => {
      const w = clampMemoWidth(startW + ev.clientX - startX)
      preferredRef.current = w
      setWidth(w)
    }
    let done = false
    const cleanup = (): void => {
      if (done) return
      done = true
      resizeCleanupRef.current = null
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', cleanup)
      window.removeEventListener('pointercancel', cleanup)
      resizer.removeEventListener('lostpointercapture', cleanup)
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
      setResizing(false)
      try {
        localStorage.setItem(MEMO_WIDTH_KEY, String(Math.round(preferredRef.current)))
      } catch {
        // storage refused: the width holds for this session
      }
    }
    resizeCleanupRef.current = cleanup
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', cleanup)
    window.addEventListener('pointercancel', cleanup)
    resizer.addEventListener('lostpointercapture', cleanup)
    resizer.setPointerCapture(e.pointerId)
  }

  return (
    <div
      className={`memo-side${open ? '' : ' collapsed'}${resizing ? ' memo-side-resizing' : ''}`}
      style={{ width }}
    >
      <MemoPanel {...props} />
      {open && <div className="memo-side-resizer" onPointerDown={startResize} />}
    </div>
  )
}
