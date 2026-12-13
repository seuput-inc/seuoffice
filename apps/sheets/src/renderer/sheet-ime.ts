import { DOCS_FORMULA_BAR_EDITOR_UNIT_ID_KEY, DOCS_NORMAL_EDITOR_UNIT_ID_KEY } from '@univerjs/core'
import { DocSelectionRenderService } from '@univerjs/docs-ui'

const ids = new Set([
  `__editor_${DOCS_NORMAL_EDITOR_UNIT_ID_KEY}`,
  `__editor_${DOCS_FORMULA_BAR_EDITOR_UNIT_ID_KEY}`,
])

const candidateKeys = new Set([
  'Enter',
  'NumpadEnter',
  'Tab',
  'ArrowUp',
  'ArrowDown',
  'ArrowLeft',
  'ArrowRight',
  'Escape',
  'Backspace',
  'Delete',
])

function isSheetEditor(target: EventTarget | null): target is HTMLElement {
  return target instanceof HTMLElement && ids.has(target.id)
}

type Range = ReturnType<DocSelectionRenderService['getAllTextRanges']>[number]
type Input = { event: Event; content: string; activeRange: Range | null; rangeList: Range[] }
type Notify = (config: Input) => void
interface Editor {
  _eventHandle(event: Event, notify: Notify): void
  _getActiveRange(): Range | null
  getAllTextRanges(): Range[]
  _onInputBefore$: { next(config: Input): void }
}

interface Session {
  start?: Notify
  pending?: Promise<void>
  committed?: string
  update?: string
}

/** Install before Univer's shortcut service attaches its window capture listener. */
export function installSheetIme(): () => void {
  const composing = new WeakSet<HTMLElement>()
  const sessions = new WeakMap<HTMLElement, Session>()
  const proto = DocSelectionRenderService.prototype as unknown as Editor
  const original = proto._eventHandle
  const keydown = (event: KeyboardEvent) => {
    if (!isSheetEditor(event.target)) return
    if (!candidateKeys.has(event.key) && !candidateKeys.has(event.code)) return
    // Let the browser edit or confirm the candidate. While the IME owns
    // the key, the grid must not also move, cancel or erase a selection.
    if (event.isComposing || event.keyCode === 229 || composing.has(event.target))
      event.stopImmediatePropagation()
  }
  window.addEventListener('keydown', keydown, true)
  proto._eventHandle = function (event, notify) {
    const target = event.target
    if (!isSheetEditor(target)) return original.call(this, event, notify)
    const session = sessions.get(target) ?? {}
    sessions.set(target, session)
    if (!(event instanceof CompositionEvent)) {
      if (event.type === 'blur') composing.delete(target)
      if (
        event instanceof InputEvent &&
        session.committed &&
        (event.inputType === 'insertFromComposition' ||
          event.inputType === 'insertCompositionText') &&
        event.data === session.committed
      ) {
        // Some engines follow compositionend with the very same input.
        delete session.committed
        target.textContent = ''
        return
      }
      delete session.committed
      return original.call(this, event, notify)
    }
    const start = event.type === 'compositionstart'
    const end = event.type === 'compositionend'
    if (start) {
      composing.add(target)
      delete session.update
    } else if (end) {
      // Some keyboards send the completed syllable only at the end.
      // Univer opens the cell and starts its undo record on the update.
      if (event.data !== (session.update ?? '')) {
        target.dispatchEvent(new CompositionEvent('compositionupdate', { data: event.data }))
      }
      composing.delete(target)
      session.committed = event.data
    } else {
      if ((session.update ?? '') === event.data) return
      session.update = event.data
    }
    if (!end) delete session.committed

    // The stock event bridge clears innerHTML on every update. Removing
    // the live composing node breaks the browser's Hangul replacement range.
    const content = target.textContent ?? ''
    if (end) {
      target.textContent = ''
      if (session.update === undefined) return
    }
    const deliver = () => {
      if (!target.isConnected) return
      const config: Input = {
        event,
        content,
        activeRange: this._getActiveRange(),
        rangeList: this.getAllTextRanges(),
      }
      if (start) {
        if (!config.activeRange) session.start = notify
        else delete session.start
      } else if (session.start && event.data) {
        // Typing into a selected cell can create its first caret only when
        // the input-before listener opens the editor. Seed the IME there.
        this._onInputBefore$.next(config)
        config.activeRange = this._getActiveRange()
        config.rangeList = this.getAllTextRanges()
        if (config.activeRange) {
          session.start(config)
          delete session.start
        }
      }
      notify(config)
    }
    // Univer updates its previous text and resets the composition range
    // after awaiting the doc command. A syllable may end and restart in
    // one turn, so drain overlapping events after those promises settle.
    if (!session.pending) {
      deliver()
      if (start || end) return
    }
    const pending = session.pending ? session.pending.then(deliver) : Promise.resolve()
    const done =
      start || end
        ? pending
        : pending.then(() => new Promise<void>((resolve) => setTimeout(resolve, 0)))
    session.pending = done
    void done.then(() => {
      if (session.pending === done) delete session.pending
    })
  }
  return () => {
    window.removeEventListener('keydown', keydown, true)
    proto._eventHandle = original
  }
}
