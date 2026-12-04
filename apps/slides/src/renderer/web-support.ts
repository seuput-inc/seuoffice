// What the web page leaves to the desktop app. Its bridge names the members it refuses
// (`slidesApi.webUnavailable`); the desktop bridge names none, so nothing here changes the desktop.
import type { MouseEvent as ReactMouseEvent } from 'react'
import type { SlidesApi } from '../shared/ipc'
import { showToast } from './components/toast-bus'
import { t } from './i18n/locale'

/** The notice is shown once per burst of attempts, not on every drag frame */
const NOTICE_GAP_MS = 3000
let shownAt = -Infinity

/** Tell the person that the desktop app does what this page cannot */
export function explainDesktopOnly(now = Date.now()): void {
  if (now - shownAt < NOTICE_GAP_MS) return
  shownAt = now
  showToast(t('appWebDesktopOnly'), 'error')
}

let unavailable: ReadonlySet<keyof SlidesApi> | undefined

/** Whether a command needs any of `members` and this page refuses one of them */
export function desktopOnly(...members: Array<keyof SlidesApi>): boolean {
  unavailable ??= new Set(window.slidesApi?.webUnavailable ?? [])
  return members.some((member) => unavailable!.has(member))
}

/**
 * Button props for a command the page leaves to the desktop app, spread after the button's own:
 * it reads as off, its tip says where it works, and a click explains instead of starting it.
 * Not `disabled`, which would swallow the hover that shows the tip.
 */
export function desktopOnlyButton(off: boolean): {
  'aria-disabled'?: true
  'data-web-off'?: ''
  'data-tip'?: string
  onMouseDown?: (e: ReactMouseEvent) => void
  onClick?: (e: ReactMouseEvent) => void
} {
  if (!off) return {}
  return {
    'aria-disabled': true,
    'data-web-off': '',
    'data-tip': t('appWebDesktopOnlyTip'),
    onMouseDown: (e) => e.stopPropagation(),
    onClick: (e) => {
      e.stopPropagation()
      explainDesktopOnly()
    },
  }
}
