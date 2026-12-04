/** Transient feedback for user-triggered actions (save etc.): a pill centred
 * just below the ribbon that auto-dismisses. The status bar stays the durable
 * log. Long text wraps instead of being cut; an error can be closed, and
 * pointing at it holds it on screen. Trigger via showToast from './toast-bus'
 * (kept component-only here so React Fast Refresh works in dev). */
import { useEffect, useRef, useState } from 'react'
import { t } from './i18n/locale'
import { setToastEmitter, type ToastData } from './toast-bus'

const FADE_MS = 200
/// Time left on screen after the pointer leaves an error it held.
const AFTER_HOVER_MS = 1500

/** The top of the sheet area, so the toast never covers the ribbon above it. */
function belowRibbon(): number | null {
  const top = document.querySelector('.workbook-area')?.getBoundingClientRect().top
  return top !== undefined && Number.isFinite(top) && top > 0 ? Math.round(top) + 12 : null
}

interface ToastControls {
  hold: () => void
  release: () => void
  dismiss: () => void
}

export function ToastHost() {
  const [toast, setToast] = useState<ToastData | null>(null)
  const [visible, setVisible] = useState(false)
  const [top, setTop] = useState<number | null>(null)
  const controls = useRef<ToastControls | null>(null)
  useEffect(() => {
    let hideTimer: number | undefined
    let clearTimer: number | undefined
    let raf = 0
    const stopTimers = () => {
      window.clearTimeout(hideTimer)
      window.clearTimeout(clearTimer)
    }
    const hideAfter = (ms: number) => {
      stopTimers()
      hideTimer = window.setTimeout(() => setVisible(false), ms)
      // keep the node mounted through the fade-out transition
      clearTimer = window.setTimeout(() => setToast(null), ms + FADE_MS)
    }
    controls.current = {
      hold: stopTimers,
      release: () => hideAfter(AFTER_HOVER_MS),
      dismiss: () => hideAfter(0),
    }
    setToastEmitter((next) => {
      stopTimers()
      window.cancelAnimationFrame(raf)
      setTop(belowRibbon())
      setToast(next)
      // Mount hidden first: CSS transitions don't run on initial mount, so
      // the show class lands a frame later for the fade/slide-in to play.
      setVisible(false)
      raf = window.requestAnimationFrame(() => {
        raf = window.requestAnimationFrame(() => setVisible(true))
      })
      hideAfter(next.kind === 'error' ? 4000 : 2000)
    })
    return () => {
      setToastEmitter(null)
      controls.current = null
      stopTimers()
      window.cancelAnimationFrame(raf)
    }
  }, [])
  if (!toast) return null
  const error = toast.kind === 'error'
  return (
    <div
      className={`app-toast ${toast.kind}${visible ? ' show' : ''}`}
      role="status"
      style={top === null ? undefined : { top }}
      onMouseEnter={error ? () => controls.current?.hold() : undefined}
      onMouseLeave={error ? () => controls.current?.release() : undefined}
    >
      <svg
        className="app-toast-icon"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth={1.5}
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden
      >
        {toast.kind === 'success' ? (
          <>
            <circle cx="12" cy="12" r="9" />
            <path d="m8.2 12.3 2.6 2.6 5-5" />
          </>
        ) : (
          <>
            <circle cx="12" cy="12" r="9" />
            <path d="M12 7.5v5.3" />
            <path d="M12 16.4v.1" />
          </>
        )}
      </svg>
      <span className="app-toast-text">{toast.text}</span>
      {error && (
        <button
          type="button"
          className="app-toast-close"
          aria-label={t('appClose')}
          onClick={() => controls.current?.dismiss()}
        >
          ×
        </button>
      )}
    </div>
  )
}
