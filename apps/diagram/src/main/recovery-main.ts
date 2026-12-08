/**
 * Crash-recovery copies of diagrams, on the main-process side (spec "work is
 * not lost", 1, 2, 5.4, 7).
 *
 * The renderer makes a copy's bytes (what a save would write now) and hands
 * them over; they go through the shared recovery store into
 * `<userData>/diagram-autosave`. The user's file and folders are never
 * written here: a diagram with a file keeps one copy under the hash of its path,
 * an untitled diagram one copy under an id of its own (`untitled/<id>.drawio`).
 *
 * Each view remembers which copies are its own: the ones it wrote and the one
 * it was restored from. Those, and only those, go when its diagram is saved
 * ('saved'), dropped with "Don't Save" ('dontSave') or closed without unsaved
 * changes ('closedClean'). A view whose renderer crashed, or one closed while
 * the app is ending, deletes nothing (the store refuses during shutdown).
 *
 * After "Don't Save" the view takes no copy while its tab closes, and the
 * closing tab takes any copy that landed meanwhile. After a short hold the
 * renderer is asked for a copy again; the shared store turns it away until
 * the window's close is cancelled (a later tab's Cancel), so a tab left
 * waiting for another tab's prompt writes nothing back, and one that stays
 * open copies again.
 *
 * The per-view bookkeeping is the shared binary-view controller; this module
 * binds it to the diagram kind and keeps the names the rest of main imports.
 */
import { app, dialog } from 'electron'
import type { RecoveryEditorKind, RecoveryStore } from '@seuoffice/electron-utils'
import { createBinaryViewRecovery } from '@seuoffice/electron-utils/recovery-view'
import { getUiLang } from '@seuoffice/i18n'

export { DONT_SAVE_HOLD_MS } from '@seuoffice/electron-utils/recovery-view'

// The shared store keeps copies only for the kinds it lists (RECOVERY_EDITOR_KINDS);
// the shell wiring adds 'diagram' there, until then a copy is refused, not misfiled.
const KIND = 'diagram' as unknown as RecoveryEditorKind

const recovery = createBinaryViewRecovery({
  kind: KIND,
  untitledExt: '.drawio',
  userDataDir: () => app.getPath('userData'),
  dialog: () => dialog,
  lang: getUiLang,
})

/** Whether the shared store keeps copies for this editor yet (see KIND). */
export const recoveryAvailable = recovery.available

/** The shared store over this app's data folder. */
export function diagramRecoveryStore(): RecoveryStore {
  return recovery.store
}

export const {
  fileIdentity: fileRecoveryIdentity,
  viewIdentity: viewRecoveryIdentity,
  viewIdentityIfAny: viewRecoveryIdentityIfAny,
  writeViewCopy,
  viewSaved,
  viewDropped,
  viewCrashed,
  viewGone,
  viewSaveAsDefault,
  setViewOpenDecision,
  resolveViewOpen,
  viewRestoredUntitled,
  takeUntitledCopy,
  viewFileRenamed,
} = recovery
