import type { ReactElement } from 'react'
import type { Params } from '@seuoffice/i18n'
import { MEMO_NOT_COPIED_EVENT, MEMO_REMOVED_EVENT } from '../../studio-plugin/agent-plugin.mjs'
import { useI18n, type StringKey } from './i18n/locale'

/** The editor's own Insert > Memo menu asks the app to open the memo editor. */
export const MEMO_INSERT_EVENT = 'ieum:memo-insert'

/** A notice the app shows once, outside the panel. */
export interface MemoNotice {
  key: StringKey
  params?: Params
  /** a refused action is an error; news from the document is information */
  tone?: 'info' | 'error'
}

/** The two events the plugin fires on the editor's window, as one app notice. */
export function memoNoticeOf(
  name: string,
  detail: unknown,
): { key: StringKey; params?: Params } | null {
  const value = (detail ?? {}) as { count?: unknown }
  const raw = typeof value.count === 'number' && Number.isFinite(value.count) ? value.count : 1
  const count = Math.max(1, Math.floor(raw))
  if (name === MEMO_REMOVED_EVENT) return { key: 'memoRemoved', params: { count } }
  if (name === MEMO_NOT_COPIED_EVENT) return { key: 'memoNotCopied' }
  return null
}

/** Whether the memo column is out, remembered across launches. */
export const MEMO_OPEN_KEY = 'hwpapp.memoPanel'
/** The shared dock's old mode ('ai' | 'memo'): read once, so a memo panel left out stays out. */
export const LEGACY_DOCK_MODE_KEY = 'hwpapp.sidePanel'
/** The column's width the user dragged it to. */
export const MEMO_WIDTH_KEY = 'hwpapp.memoPanelWidth'
export const MEMO_WIDTH_DEFAULT = 300
export const MEMO_WIDTH_MIN = 240
/** The widest the column gets, also never more than this share of the window. */
export const MEMO_WIDTH_MAX = 480
const MEMO_WIDTH_SHARE = 0.4

type FlagStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>

/** The width kept within its bounds for a window this wide. */
export function clampMemoWidth(width: number, windowWidth = window.innerWidth): number {
  const max = Math.max(
    MEMO_WIDTH_MIN,
    Math.min(MEMO_WIDTH_MAX, Math.round(windowWidth * MEMO_WIDTH_SHARE)),
  )
  return Math.min(Math.max(width, MEMO_WIDTH_MIN), max)
}

/** The width the user chose last time, or the default. */
export function loadMemoWidth(storage: FlagStorage = localStorage): number {
  try {
    const saved = Number(storage.getItem(MEMO_WIDTH_KEY))
    return Number.isFinite(saved) && saved > 0
      ? Math.min(Math.max(saved, MEMO_WIDTH_MIN), MEMO_WIDTH_MAX)
      : MEMO_WIDTH_DEFAULT
  } catch {
    return MEMO_WIDTH_DEFAULT
  }
}

/** Whether the column starts out; a memo panel left out in the old shared dock stays out. */
export function memoPanelInitiallyOpen(storage: FlagStorage = localStorage): boolean {
  try {
    const saved = storage.getItem(MEMO_OPEN_KEY)
    if (saved !== null) return saved === '1'
    return storage.getItem(LEGACY_DOCK_MODE_KEY) === 'memo'
  } catch {
    return false
  }
}

/** Remember the open state; the old dock mode has been read by now and goes. */
export function rememberMemoPanelOpen(open: boolean, storage: FlagStorage = localStorage): void {
  try {
    storage.setItem(MEMO_OPEN_KEY, open ? '1' : '0')
    storage.removeItem(LEGACY_DOCK_MODE_KEY)
  } catch {
    // storage refused: the column still works for this session
  }
}

/** The top bar's button: the editor has no ribbon, so this is the memo column's way in. */
export function MemoToggle({ open, onToggle }: { open: boolean; onToggle(): void }): ReactElement {
  const { t } = useI18n()
  return (
    <button
      type="button"
      className={`memo-toggle${open ? ' on' : ''}`}
      aria-pressed={open}
      onClick={onToggle}
    >
      <svg
        width="14"
        height="14"
        viewBox="0 0 16 16"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.3"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <path d="M2.5 3.5a1 1 0 0 1 1-1h9a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1H7l-3 2.5V11h-.5a1 1 0 0 1-1-1z" />
        <path d="M5.5 5.75h5M5.5 8h3.5" strokeLinecap="round" />
      </svg>
      <span>{t('memoOpen')}</span>
    </button>
  )
}
