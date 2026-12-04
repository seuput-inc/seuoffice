import { useEffect, useState, type RefObject } from 'react'

import { useI18n } from './i18n/locale'

/** Where the ribbon body sits in the header, and which of its edges hide groups */
export interface RibbonCue {
  readonly top: number
  readonly height: number
  readonly left: boolean
  readonly right: boolean
}

/** The edges of a scroller that hide content; null when it all fits */
export function ribbonCue(body: {
  readonly scrollLeft: number
  readonly scrollWidth: number
  readonly clientWidth: number
  readonly clientHeight: number
  readonly offsetTop: number
}): RibbonCue | null {
  const hidden = body.scrollWidth - body.clientWidth
  // a sub-pixel remainder of a zoomed page is not a hidden group
  const left = body.scrollLeft > 1
  const right = body.scrollLeft < hidden - 1
  if (!left && !right) return null
  return { top: body.offsetTop, height: body.clientHeight, left, right }
}

const sameCue = (a: RibbonCue | null, b: RibbonCue | null): boolean =>
  a === b ||
  (a !== null &&
    b !== null &&
    a.top === b.top &&
    a.height === b.height &&
    a.left === b.left &&
    a.right === b.right)

/**
 * Arrows on the edges of a ribbon body wider than the window. Its scrollbar is
 * the only sign of the groups past the edge, and macOS hides scrollbars until
 * the row is scrolled, so AutoSum, Sort & Filter or Find sat out of sight with
 * nothing saying so. An arrow shows while that side hides groups and scrolls
 * the row by most of its width. The body is found in `host` by its
 * `data-ribbon-body` marker, as each tab renders a body of its own.
 */
export function RibbonScrollCues({
  host,
}: {
  readonly host: RefObject<HTMLElement | null>
}): React.JSX.Element | null {
  const { t } = useI18n()
  const [cue, setCue] = useState<RibbonCue | null>(null)
  const [body, setBody] = useState<HTMLElement | null>(null)

  useEffect(() => {
    const root = host.current
    // no layout to measure without ResizeObserver (jsdom)
    if (!root || typeof ResizeObserver === 'undefined') return
    let current: HTMLElement | null = null
    const measure = (): void => {
      const next = current ? ribbonCue(current) : null
      setCue((previous) => (sameCue(previous, next) ? previous : next))
    }
    const resize = new ResizeObserver(measure)
    // a tab switch mounts another body; a changed selection can widen or narrow this one
    const attach = (): void => {
      const next = root.querySelector<HTMLElement>('[data-ribbon-body]')
      if (next !== current) {
        current?.removeEventListener('scroll', measure)
        if (current) resize.unobserve(current)
        current = next
        setBody(next)
        if (next) {
          next.addEventListener('scroll', measure, { passive: true })
          resize.observe(next)
        }
      }
      measure()
    }
    const mutations = new MutationObserver(attach)
    mutations.observe(root, { childList: true, subtree: true })
    attach()
    return () => {
      mutations.disconnect()
      resize.disconnect()
      current?.removeEventListener('scroll', measure)
    }
  }, [host])

  if (!cue || !body) return null
  const scroll = (direction: -1 | 1): void => {
    body.scrollBy({ left: direction * Math.max(120, body.clientWidth * 0.6), behavior: 'smooth' })
  }
  const style = { top: cue.top, height: cue.height }
  // Out of the tab order: every ribbon control is reachable by Tab, which scrolls it on screen
  return (
    <>
      {cue.left && (
        <button
          type="button"
          className="ribbon-scroll-cue left"
          style={style}
          tabIndex={-1}
          aria-label={t('appRibbonScrollLeft')}
          data-tip={t('appRibbonScrollLeft')}
          onClick={() => scroll(-1)}
        >
          ‹
        </button>
      )}
      {cue.right && (
        <button
          type="button"
          className="ribbon-scroll-cue right"
          style={style}
          tabIndex={-1}
          aria-label={t('appRibbonScrollRight')}
          data-tip={t('appRibbonScrollRight')}
          onClick={() => scroll(1)}
        >
          ›
        </button>
      )}
    </>
  )
}
