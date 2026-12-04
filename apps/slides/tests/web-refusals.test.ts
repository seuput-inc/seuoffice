/**
 * What becomes of a refusal nobody awaited on the web page (src/web/refusals.ts): one the page
 * refused on purpose goes no further, a desktop-only one is explained, and any other error still
 * surfaces as the uncaught rejection it is.
 */
import { describe, expect, it, vi } from 'vitest'
import { WebUnsupportedError } from '@seuoffice/web-platform'
import { RefusedEdit, guardUnansweredRefusals } from '../src/web/refusals'

/** An unawaited rejection as the page's window dispatches it */
function unhandled(target: EventTarget, reason: unknown): Event {
  const event = Object.assign(new Event('unhandledrejection', { cancelable: true }), { reason })
  target.dispatchEvent(event)
  return event
}

describe('guardUnansweredRefusals', () => {
  it('stops a co-editing refusal that already explained itself', () => {
    const target = new EventTarget()
    const explain = vi.fn()
    guardUnansweredRefusals(target as unknown as Window, explain)
    expect(unhandled(target, new RefusedEdit('not while editing together')).defaultPrevented).toBe(
      true,
    )
    expect(explain).not.toHaveBeenCalled()
  })

  it('stops and explains a desktop-only refusal', () => {
    const target = new EventTarget()
    const explain = vi.fn()
    guardUnansweredRefusals(target as unknown as Window, explain)
    expect(unhandled(target, new WebUnsupportedError('slides.edit')).defaultPrevented).toBe(true)
    expect(explain).toHaveBeenCalledOnce()
  })

  it('lets every other rejection surface', () => {
    const target = new EventTarget()
    const explain = vi.fn()
    guardUnansweredRefusals(target as unknown as Window, explain)
    expect(unhandled(target, new Error('a real failure')).defaultPrevented).toBe(false)
    expect(unhandled(target, 'a string').defaultPrevented).toBe(false)
    expect(explain).not.toHaveBeenCalled()
  })
})
