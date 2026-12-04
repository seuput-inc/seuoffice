// Edits the page refuses on purpose, and what becomes of a refusal nobody awaited.
import { WebUnsupportedError } from '@seuoffice/web-platform'

/**
 * An edit the page refused and already explained to the person (co-editing's notices). The
 * renderer's call still rejects, so a caller that waits for the answer sees the refusal.
 */
export class RefusedEdit extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'RefusedEdit'
  }
}

/**
 * A refusal nobody waited for (a menu, a shortcut or a drag that starts an edit and moves on)
 * would surface as an uncaught rejection: it goes no further. A desktop-only refusal is
 * explained with `explainDesktopOnly`; a RefusedEdit already was. Anything else still surfaces.
 */
export function guardUnansweredRefusals(
  target: Pick<Window, 'addEventListener'>,
  explainDesktopOnly: () => void,
): void {
  target.addEventListener('unhandledrejection', (event) => {
    const { reason } = event as PromiseRejectionEvent
    if (reason instanceof RefusedEdit) {
      event.preventDefault()
    } else if (reason instanceof WebUnsupportedError) {
      event.preventDefault()
      explainDesktopOnly()
    }
  })
}
