/**
 * Crash-recovery controller for text-backed editors (Markdown, HTML, and any
 * future UTF-8 text editor). Pure TypeScript with zero runtime Electron import.
 */
import { basename } from 'node:path'
import type { BrowserWindow } from 'electron'
import type {
  RecoveryEditorContract,
  RecoveryOpenFileRequest,
  RecoveryOpenUntitledRequest,
} from './recovery-contract'
import { resolveRecoveryOnOpen, type RecoveryMessageBox } from './recovery-prompt'
import {
  createRecoveryStore,
  isUntitledIdentity,
  newUntitledRecoveryId,
  type RecoveryEditorKind,
  type RecoveryIdentity,
  type RecoveryStore,
} from './recovery-store'
import { isHeadlessMode } from './headless-mode'

/** How long `writeCopiesNow` waits for one renderer to send its copy. */
export const RECOVERY_FLUSH_TIMEOUT_MS = 3_000

/** Narrow structural subset of Electron `WebContents` required by text recovery. */
export interface TextRecoveryWebContents {
  readonly id: number
  isDestroyed(): boolean
  reload(): void
  send(channel: string, ...args: unknown[]): void
  once(event: 'render-process-gone', listener: () => void): unknown
}

export interface TextRecoveryHost<
  TContents extends TextRecoveryWebContents = TextRecoveryWebContents,
> {
  readonly kind: RecoveryEditorKind
  /** File extension for untitled copies (e.g. `'.md'`, `'.html'`). */
  readonly untitledExt: string
  readonly userDataDir: () => string
  readonly dialog: RecoveryMessageBox
  readonly parentOf: (contents: TContents) => BrowserWindow | null
  readonly lang: () => string
  /** The document's save target; undefined while untitled. */
  readonly savePath: (wcId: number) => string | undefined
  /** The file the view opens (its pending open); undefined for an untitled view. */
  readonly openPath: (wcId: number) => string | undefined
  /** Main process's unsaved-changes flag for the view. */
  readonly isDirty: (wcId: number) => boolean
  /** Point an existing view at `filePath`: grant it, make it the open path and save target. */
  readonly adoptFile: (contents: TContents, filePath: string) => void
  /** The restored text replaces the file's: record the disk state the save guard compares with. */
  readonly restoredFile?: (wcId: number, filePath: string) => void
  /** Last-resort title of an untitled document's copy. */
  readonly untitledFallbackTitle: () => string
  /** Main -> renderer channel asking the renderer to send its copy now. */
  readonly flushChannel: string
  /** Optional flush wait timeout override in milliseconds (default `3_000`). */
  readonly flushTimeoutMs?: number
}

/** Result of writing a text recovery copy. */
export type TextRecoveryWriteResult = 'written' | 'superseded' | 'unchanged' | 'skipped'

interface ViewState<TContents extends TextRecoveryWebContents> {
  contents: TContents
  untitled?: RecoveryIdentity | undefined
  lastText: string | null
  owns: boolean
  crashed: boolean
  asked: boolean
  resolving: boolean
  decision?: RecoveryOpenFileRequest['decision'] | undefined
  untitledSeed?: RecoveryIdentity | undefined
  title?: string | undefined
  saveAsDefaultPath?: string | undefined
  renamedFrom?: RecoveryIdentity | undefined
  writtenAs?: RecoveryIdentity | undefined
  flushWaiters: (() => void)[]
}

/** A restored copy's text (see `TextRecovery.resolveOpen`). */
export interface RecoveredText {
  text: string
  originalPath?: string
}

export interface TextRecovery<TContents extends TextRecoveryWebContents = TextRecoveryWebContents> {
  track(contents: TContents): void
  forget(wcId: number): void
  writeCopy(contents: TContents, text: string | null): Promise<TextRecoveryWriteResult>
  identityOf(wcId: number): RecoveryIdentity | null
  saved(wcId: number, before: RecoveryIdentity | null): void
  dontSave(wcId: number): void
  renamed(wcId: number, oldPath: string): void
  saveToPathFailed(wcId: number, filePath: string): void
  resolveOpen(contents: TContents): Promise<RecoveredText | null>
  saveAsDefaultPath(wcId: number): string | undefined
  setTitle(wcId: number, title: string): void
  setTitleSource(source: ((contents: TContents) => string | undefined) | null): void
  readonly contract: RecoveryEditorContract
}

export function createTextRecovery<
  TContents extends TextRecoveryWebContents = TextRecoveryWebContents,
>(host: TextRecoveryHost<TContents>): TextRecovery<TContents> {
  const views = new Map<number, ViewState<TContents>>()
  const flushTimeoutMs = host.flushTimeoutMs ?? RECOVERY_FLUSH_TIMEOUT_MS
  let store: RecoveryStore | null = null
  let titleSource: ((contents: TContents) => string | undefined) | null = null

  const getStore = (): RecoveryStore => {
    store ??= createRecoveryStore({ userDataDir: host.userDataDir })
    return store
  }

  const quietly = (what: string, task: () => void): void => {
    try {
      task()
    } catch (error) {
      console.warn(`[${host.kind}] recovery ${what} failed:`, error)
    }
  }

  const stateOf = (contents: TContents): ViewState<TContents> => {
    let state = views.get(contents.id)
    if (!state) {
      state = {
        contents,
        lastText: null,
        owns: false,
        crashed: false,
        asked: false,
        resolving: false,
        flushWaiters: [],
      }
      views.set(contents.id, state)
    }
    return state
  }

  const identityFor = (wcId: number, state: ViewState<TContents>): RecoveryIdentity => {
    const filePath = host.savePath(wcId)
    if (filePath) return { kind: host.kind, filePath }
    state.untitled ??= {
      kind: host.kind,
      untitledId: newUntitledRecoveryId(),
      ext: host.untitledExt,
    }
    return state.untitled
  }

  const copyTitle = (state: ViewState<TContents>, identity: RecoveryIdentity): string => {
    if (!isUntitledIdentity(identity)) return basename(identity.filePath)
    let fromShell: string | undefined
    try {
      fromShell = titleSource?.(state.contents)
    } catch {
      fromShell = undefined
    }
    return fromShell || state.title || host.untitledFallbackTitle()
  }

  const settleFlush = (state: ViewState<TContents>): void => {
    for (const resolve of state.flushWaiters.splice(0)) resolve()
  }

  const reloadIfAsked = (state: ViewState<TContents>): void => {
    if (!state.asked || state.contents.isDestroyed()) return
    state.asked = false
    state.contents.reload()
  }

  const sameIdentity = (a: RecoveryIdentity, b: RecoveryIdentity): boolean =>
    isUntitledIdentity(a)
      ? isUntitledIdentity(b) && a.kind === b.kind && a.untitledId === b.untitledId
      : !isUntitledIdentity(b) && a.kind === b.kind && a.filePath === b.filePath

  const showsCopy = (
    wcId: number,
    state: ViewState<TContents>,
    identity: RecoveryIdentity,
  ): boolean => {
    if (state.writtenAs && sameIdentity(state.writtenAs, identity)) return true
    if (state.untitled && sameIdentity(state.untitled, identity)) return true
    if (isUntitledIdentity(identity)) return false
    return host.savePath(wcId) === identity.filePath || host.openPath(wcId) === identity.filePath
  }

  const deleteFor = (
    state: ViewState<TContents>,
    identity: RecoveryIdentity,
    reason: 'saved' | 'dontSave' | 'closedClean',
  ): void => {
    quietly('delete', () => {
      getStore().deleteCopy(identity, reason)
    })
    state.lastText = null
    state.owns = false
    state.writtenAs = undefined
    let shared = false
    for (const [id, other] of views) {
      if (other === state || !showsCopy(id, other, identity)) continue
      other.lastText = null
      other.owns = false
      other.writtenAs = undefined
      shared = true
    }
    if (reason === 'dontSave' && shared) {
      quietly('resume', () => getStore().clearDiscarded(identity))
    }
  }

  async function readText(identity: RecoveryIdentity): Promise<string | null> {
    try {
      const bytes = await getStore().readCopy(identity)
      return bytes ? bytes.toString('utf8') : null
    } catch {
      return null
    }
  }

  const siblingOwnsPath = (wcId: number, filePath: string): boolean => {
    for (const [id, other] of views) {
      if (id === wcId || other.contents.isDestroyed() || other.resolving) continue
      if (host.savePath(id) === filePath || host.openPath(id) === filePath) return true
    }
    return false
  }

  const recovery: TextRecovery<TContents> = {
    track(contents) {
      const state = stateOf(contents)
      contents.once('render-process-gone', () => {
        state.crashed = true
        settleFlush(state)
      })
    },

    forget(wcId) {
      const state = views.get(wcId)
      if (!state) return
      views.delete(wcId)
      settleFlush(state)
      if (state.crashed || host.isDirty(wcId) || !state.owns) return
      deleteFor(state, identityFor(wcId, state), 'closedClean')
    },

    async writeCopy(contents, text) {
      const state = views.get(contents.id)
      if (!state) return 'skipped'
      try {
        if (text === null || state.resolving || state.crashed) return 'skipped'
        if (!host.isDirty(contents.id)) return 'skipped'
        if (text === state.lastText) return 'unchanged'
        const identity = identityFor(contents.id, state)
        const result = await getStore().writeCopy(identity, Buffer.from(text, 'utf8'), {
          title: copyTitle(state, identity),
        })
        if (result === 'written') {
          state.lastText = text
          state.owns = true
          state.writtenAs = identity
          const old = state.renamedFrom
          state.renamedFrom = undefined
          if (old) quietly('delete', () => getStore().deleteCopy(old, 'closedClean'))
        }
        return result
      } finally {
        settleFlush(state)
      }
    },

    identityOf(wcId) {
      const state = views.get(wcId)
      return state ? identityFor(wcId, state) : null
    },

    saved(wcId, before) {
      const state = views.get(wcId)
      if (!state) return
      if (before) deleteFor(state, before, 'saved')
      else {
        state.lastText = null
        state.owns = false
      }
      if (host.savePath(wcId)) {
        state.untitled = undefined
        state.saveAsDefaultPath = undefined
      }
    },

    dontSave(wcId) {
      const state = views.get(wcId)
      if (!state) return
      deleteFor(state, identityFor(wcId, state), 'dontSave')
    },

    saveToPathFailed(wcId, filePath) {
      const state = views.get(wcId)
      if (!state) return
      const target: RecoveryIdentity = { kind: host.kind, filePath }
      if (sameIdentity(identityFor(wcId, state), target)) return
      if (!state.writtenAs || !sameIdentity(state.writtenAs, target)) return
      deleteFor(state, target, 'dontSave')
      quietly('resume', () => getStore().clearDiscarded(target))
    },

    renamed(wcId, oldPath) {
      const state = views.get(wcId)
      if (!state || !state.owns) return
      state.renamedFrom = { kind: host.kind, filePath: oldPath }
      state.lastText = null
      state.owns = false
      if (!state.contents.isDestroyed()) state.contents.send(host.flushChannel)
    },

    async resolveOpen(contents) {
      const state = stateOf(contents)
      state.asked = true
      if (isHeadlessMode()) return null
      const seed = state.untitledSeed
      if (seed) {
        state.untitledSeed = undefined
        const text = await readText(seed)
        if (text === null) return null
        quietly('mark loaded', () => getStore().markCopyLoaded(seed))
        state.owns = true
        const originalPath =
          state.saveAsDefaultPath ?? (isUntitledIdentity(seed) ? undefined : seed.filePath)
        return originalPath ? { text, originalPath } : { text }
      }
      const filePath = host.openPath(contents.id)
      if (!filePath) return null
      const identity: RecoveryIdentity = { kind: host.kind, filePath }
      const decision = state.decision
      state.decision = undefined
      if (decision === 'original') return null
      if (decision === 'restore') {
        const text = await readText(identity)
        if (text === null) return null
        quietly('mark loaded', () => getStore().markCopyLoaded(identity))
        state.owns = true
        host.restoredFile?.(contents.id, filePath)
        return { text }
      }
      if (siblingOwnsPath(contents.id, filePath)) return null
      state.resolving = true
      try {
        const result = await resolveRecoveryOnOpen({
          store: getStore(),
          identity,
          dialog: host.dialog,
          parent: host.parentOf(contents),
          lang: host.lang(),
        })
        if (result.action !== 'restore') return null
        state.owns = true
        host.restoredFile?.(contents.id, filePath)
        return { text: result.bytes.toString('utf8') }
      } catch (error) {
        console.warn(`[${host.kind}] recovery open failed:`, error)
        return null
      } finally {
        state.resolving = false
      }
    },

    saveAsDefaultPath(wcId) {
      const state = views.get(wcId)
      if (!state) return undefined
      if (state.saveAsDefaultPath) return state.saveAsDefaultPath
      return state.untitled && !isUntitledIdentity(state.untitled)
        ? state.untitled.filePath
        : undefined
    },

    setTitle(wcId, title) {
      const state = views.get(wcId)
      if (state) state.title = title
    },

    setTitleSource(source) {
      titleSource = source
    },

    contract: {
      kind: host.kind,
      async writeCopiesNow() {
        const waits: Promise<void>[] = []
        for (const [wcId, state] of views) {
          if (state.crashed || state.contents.isDestroyed() || !host.isDirty(wcId)) continue
          waits.push(
            new Promise<void>((resolve) => {
              const timer = setTimeout(resolve, flushTimeoutMs)
              state.flushWaiters.push(() => {
                clearTimeout(timer)
                resolve()
              })
              try {
                state.contents.send(host.flushChannel)
              } catch {
                settleFlush(state)
              }
            }),
          )
        }
        await Promise.all(waits)
      },
      openFileWithDecision(contents, request) {
        const typed = contents as unknown as TContents
        const state = stateOf(typed)
        host.adoptFile(typed, request.filePath)
        state.decision = request.decision
        reloadIfAsked(state)
      },
      openUntitledCopy(contents, request: RecoveryOpenUntitledRequest) {
        const typed = contents as unknown as TContents
        const state = stateOf(typed)
        state.untitled = request.copy
        state.untitledSeed = request.copy
        state.title = request.title
        state.saveAsDefaultPath = request.saveAsDefaultPath
        reloadIfAsked(state)
      },
      isUnprotectable() {
        return false
      },
    },
  }
  return recovery
}
