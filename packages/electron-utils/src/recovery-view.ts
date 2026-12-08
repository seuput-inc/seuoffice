/**
 * Per-view crash-recovery controller for binary-serialized editors
 * (Mindmap `.xmind`, Diagram `.drawio`, and similar byte-snapshot editors).
 * Pure TypeScript with zero runtime Electron import.
 */
import { readFileSync } from 'node:fs'
import type { BrowserWindow } from 'electron'
import { isHeadlessMode } from './headless-mode'
import type { RecoveryOpenUntitledRequest } from './recovery-contract'
import { resolveRecoveryOnOpen, type RecoveryMessageBox } from './recovery-prompt'
import {
  createRecoveryStore,
  isRecoveryEditorKind,
  isUntitledIdentity,
  newUntitledRecoveryId,
  type RecoveryDeleteReason,
  type RecoveryEditorKind,
  type RecoveryIdentity,
  type RecoveryStore,
  type RecoveryWriteResult,
} from './recovery-store'

/**
 * Default hold duration after "Don't Save" before asking a still-open view for
 * a fresh copy again (in case a later tab cancelled window close).
 */
export const DONT_SAVE_HOLD_MS = 5_000

export interface BinaryViewRecoveryOptions {
  readonly kind: RecoveryEditorKind
  /** File extension for untitled copies (e.g. `'.xmind'`, `'.drawio'`). */
  readonly untitledExt: string
  readonly userDataDir: () => string
  readonly dialog: RecoveryMessageBox | (() => RecoveryMessageBox)
  readonly lang: () => string
  readonly dontSaveHoldMs?: number
  /** Skip writes and open prompts during headless export (default `true`). */
  readonly respectHeadlessMode?: boolean
}

interface ViewRecoveryState {
  untitledCopy?: RecoveryIdentity | undefined
  owned: Map<string, RecoveryIdentity>
  saveAsDefault?: string | undefined
  title?: string | undefined
  decision?: 'restore' | 'original' | undefined
  crashed?: boolean | undefined
  dropped?: ReturnType<typeof setTimeout> | undefined
  blocked?: boolean | undefined
}

export interface BinaryViewRecovery {
  readonly store: RecoveryStore
  available(): boolean
  fileIdentity(filePath: string): RecoveryIdentity
  viewIdentity(wcId: number, savePath: string | undefined): RecoveryIdentity
  viewIdentityIfAny(wcId: number, savePath: string | undefined): RecoveryIdentity | null
  writeViewCopy(
    wcId: number,
    savePath: string | undefined,
    bytes: Uint8Array,
    untitledTitle: () => string,
  ): Promise<RecoveryWriteResult>
  viewSaved(wcId: number): void
  viewDropped(wcId: number, resume: () => void): void
  viewCrashed(wcId: number): void
  viewGone(wcId: number, dirty: boolean): void
  viewSaveAsDefault(wcId: number): string | undefined
  setViewOpenDecision(wcId: number, decision: 'restore' | 'original'): void
  resolveViewOpen(
    wcId: number,
    filePath: string,
    parent: BrowserWindow | null,
  ): Promise<Uint8Array | null>
  viewRestoredUntitled(wcId: number, filePath: string): void
  takeUntitledCopy(wcId: number, request: RecoveryOpenUntitledRequest): Uint8Array | null
  viewFileRenamed(wcId: number, oldPath: string, newPath: string): Promise<void>
}

export function createBinaryViewRecovery(options: BinaryViewRecoveryOptions): BinaryViewRecovery {
  const kind = options.kind
  const untitledExt = options.untitledExt
  const dontSaveHoldMs = options.dontSaveHoldMs ?? DONT_SAVE_HOLD_MS
  const respectHeadless = options.respectHeadlessMode !== false
  const views = new Map<number, ViewRecoveryState>()
  let storeInstance: RecoveryStore | null = null

  const getStore = (): RecoveryStore => {
    storeInstance ??= createRecoveryStore({ userDataDir: options.userDataDir })
    return storeInstance
  }

  const available = (): boolean => isRecoveryEditorKind(kind)

  const stateOf = (wcId: number): ViewRecoveryState => {
    let state = views.get(wcId)
    if (!state) {
      state = { owned: new Map() }
      views.set(wcId, state)
    }
    return state
  }

  const fileIdentity = (filePath: string): RecoveryIdentity => ({ kind, filePath })

  const own = (wcId: number, identity: RecoveryIdentity): void => {
    stateOf(wcId).owned.set(getStore().copyPath(identity), identity)
  }

  const adoptUntitledCopy = (wcId: number, identity: RecoveryIdentity): void => {
    stateOf(wcId).untitledCopy = identity
    own(wcId, identity)
  }

  const ownedElsewhere = (wcId: number, identity: RecoveryIdentity): boolean => {
    const key = getStore().copyPath(identity)
    for (const [other, state] of views) {
      if (other !== wcId && !state.crashed && state.owned.has(key)) return true
    }
    return false
  }

  const deleteOwned = (wcId: number, reason: RecoveryDeleteReason, forget = true): void => {
    const state = views.get(wcId)
    if (!state) return
    const recovery = getStore()
    for (const [key, identity] of state.owned) {
      if (recovery.deleteCopy(identity, reason) === 'deleted' && forget) state.owned.delete(key)
    }
  }

  const viewIdentity = (wcId: number, savePath: string | undefined): RecoveryIdentity => {
    if (savePath) return fileIdentity(savePath)
    const state = stateOf(wcId)
    state.untitledCopy ??= {
      kind,
      untitledId: newUntitledRecoveryId(),
      ext: untitledExt,
    }
    return state.untitledCopy
  }

  return {
    get store(): RecoveryStore {
      return getStore()
    },

    available,
    fileIdentity,
    viewIdentity,

    viewIdentityIfAny(wcId, savePath) {
      if (!views.has(wcId) && !savePath) return null
      return viewIdentity(wcId, savePath)
    },

    writeViewCopy(wcId, savePath, bytes, untitledTitle) {
      const barred = views.get(wcId)
      if ((respectHeadless && isHeadlessMode()) || !available()) {
        return Promise.resolve('superseded')
      }
      if (barred?.dropped !== undefined || barred?.blocked) {
        return Promise.resolve('superseded')
      }
      const identity = viewIdentity(wcId, savePath)
      own(wcId, identity)
      const title = isUntitledIdentity(identity)
        ? (stateOf(wcId).title ?? untitledTitle())
        : undefined
      return getStore().writeCopy(
        identity,
        Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength),
        title === undefined ? {} : { title },
      )
    },

    viewSaved(wcId) {
      deleteOwned(wcId, 'saved')
      const state = views.get(wcId)
      if (!state) return
      state.untitledCopy = undefined
      state.saveAsDefault = undefined
      state.title = undefined
    },

    viewDropped(wcId, resume) {
      deleteOwned(wcId, 'dontSave', false)
      const state = stateOf(wcId)
      clearTimeout(state.dropped)
      state.dropped = setTimeout(() => {
        state.dropped = undefined
        if (views.get(wcId) === state) resume()
      }, dontSaveHoldMs)
    },

    viewCrashed(wcId) {
      stateOf(wcId).crashed = true
    },

    viewGone(wcId, dirty) {
      const state = views.get(wcId)
      if (state?.dropped !== undefined) {
        clearTimeout(state.dropped)
        deleteOwned(wcId, 'dontSave')
      } else if (state && !state.crashed && !dirty) {
        deleteOwned(wcId, 'closedClean')
      }
      views.delete(wcId)
    },

    viewSaveAsDefault(wcId) {
      return views.get(wcId)?.saveAsDefault
    },

    setViewOpenDecision(wcId, decision) {
      stateOf(wcId).decision = decision
    },

    async resolveViewOpen(wcId, filePath, parent) {
      const state = stateOf(wcId)
      const decision = state.decision
      state.decision = undefined
      state.blocked = false
      if (respectHeadless && isHeadlessMode()) return null
      if (decision === 'original' || !available()) return null
      const identity = fileIdentity(filePath)
      if (ownedElsewhere(wcId, identity)) return null
      try {
        const recovery = getStore()
        if (decision === 'restore' && recovery.copyInfo(identity)) {
          recovery.setCopyState(identity, 'restoreChosen')
        }
        const result = await resolveRecoveryOnOpen({
          store: recovery,
          identity,
          dialog: typeof options.dialog === 'function' ? options.dialog() : options.dialog,
          parent,
          lang: options.lang(),
        })
        if (result.action !== 'restore') return null
        own(wcId, identity)
        return new Uint8Array(result.bytes)
      } catch (err) {
        state.blocked = true
        console.warn(`[${kind}] could not settle the recovery copy; the file opens as saved:`, err)
        return null
      }
    },

    viewRestoredUntitled(wcId, filePath) {
      adoptUntitledCopy(wcId, fileIdentity(filePath))
      stateOf(wcId).saveAsDefault = filePath
    },

    takeUntitledCopy(wcId, request) {
      const recovery = getStore()
      let bytes: Buffer
      try {
        bytes = readFileSync(recovery.copyPath(request.copy))
      } catch {
        return null
      }
      recovery.markCopyLoaded(request.copy)
      const state = stateOf(wcId)
      adoptUntitledCopy(wcId, request.copy)
      state.title = request.title
      if (request.saveAsDefaultPath) state.saveAsDefault = request.saveAsDefaultPath
      return new Uint8Array(bytes)
    },

    async viewFileRenamed(wcId, oldPath, newPath) {
      const state = views.get(wcId)
      if (!available()) return
      const recovery = getStore()
      const from = fileIdentity(oldPath)
      const key = recovery.copyPath(from)
      if (!state?.owned.has(key)) return
      try {
        const bytes = await recovery.readCopy(from)
        if (bytes) {
          const to = fileIdentity(newPath)
          own(wcId, to)
          await recovery.writeCopy(to, bytes)
        }
      } catch (err) {
        console.warn(`[${kind}] the recovery copy could not follow the renamed file:`, err)
        return
      }
      if (recovery.deleteCopy(from, 'discarded') === 'deleted') state.owned.delete(key)
    },
  }
}
