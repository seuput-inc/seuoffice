import { useCallback, useEffect, useRef, useState } from 'react'
import { aiPanelWidthAtPointer } from './ai-panel-prefs-store'
import {
  AI_PANEL_WIDTH_DEFAULT,
  clampAiPanelWidth,
  loadAiPanelWidth,
  saveAiPanelWidth,
} from './ai-panel-width'

export interface UseAiPanelResizeOptions {
  /** localStorage key used to persist panel width across launches. */
  readonly storageKey: string
  /** Optional fallback width when storage has no saved entry. */
  readonly defaultWidth?: number
  /** Force a fixed side (`'left' | 'right'`) instead of reading document prefs. */
  readonly fixedSide?: 'left' | 'right'
  /** Optional callback fired synchronously on every width change (e.g. CSS var update). */
  readonly onWidthChange?: (width: number) => void
}

export interface AiPanelResizeState {
  readonly width: number
  readonly resizing: boolean
  readonly startResize: (e: React.PointerEvent<HTMLDivElement>) => void
}

/**
 * Shared pointer-capture horizontal resize hook for all office AI side panels.
 * Respects panel side (`left`/`right` via `aiPanelWidthAtPointer` or `fixedSide`),
 * clamps to viewport bounds on window resize, and persists on pointer release.
 */
export function useAiPanelResize(options: UseAiPanelResizeOptions): AiPanelResizeState {
  const { storageKey, defaultWidth = AI_PANEL_WIDTH_DEFAULT, fixedSide, onWidthChange } = options
  const [width, setWidth] = useState<number>(() => loadAiPanelWidth(storageKey) ?? defaultWidth)
  const [resizing, setResizing] = useState(false)
  const widthRef = useRef(width)
  const onChangeRef = useRef(onWidthChange)
  onChangeRef.current = onWidthChange

  useEffect(() => {
    widthRef.current = width
    onChangeRef.current?.(width)
  }, [width])

  useEffect(() => {
    const onWindowResize = () => {
      const clamped = clampAiPanelWidth(widthRef.current)
      if (clamped !== widthRef.current) setWidth(clamped)
    }
    window.addEventListener('resize', onWindowResize)
    return () => window.removeEventListener('resize', onWindowResize)
  }, [])

  const widthAtClientX = useCallback(
    (clientX: number): number => {
      if (fixedSide === 'right') return clampAiPanelWidth(window.innerWidth - clientX)
      if (fixedSide === 'left') return clampAiPanelWidth(clientX)
      return clampAiPanelWidth(aiPanelWidthAtPointer(clientX))
    },
    [fixedSide],
  )

  const startResize = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      if (e.button !== 0) return
      e.preventDefault()
      const target = e.currentTarget
      const pointerId = e.pointerId
      try {
        target.setPointerCapture(pointerId)
      } catch {
        // Synthetic events in tests may not have an active pointer id.
      }
      setResizing(true)

      const onMove = (ev: PointerEvent) => {
        setWidth(widthAtClientX(ev.clientX))
      }
      const finish = () => {
        setResizing(false)
        saveAiPanelWidth(storageKey, widthRef.current)
        window.removeEventListener('pointermove', onMove)
        window.removeEventListener('pointerup', finish)
        window.removeEventListener('pointercancel', finish)
      }
      window.addEventListener('pointermove', onMove)
      window.addEventListener('pointerup', finish)
      window.addEventListener('pointercancel', finish)
    },
    [storageKey, widthAtClientX],
  )

  return { width, resizing, startResize }
}
