/**
 * Crash-recovery copies of mind maps, on the main-process side (spec "work is
 * not lost", 1, 2, 5.4, 7).
 *
 * The renderer makes a copy's bytes (what a save would write now) and hands
 * them over; they go through the shared recovery store into
 * `<userData>/mindmap-autosave`. The user's file and folders are never
 * written here: a map with a file keeps one copy under the hash of its path,
 * an untitled map one copy under an id of its own (`untitled/<id>.xmind`).
 *
 * Each view remembers which copies are its own: the ones it wrote and the one
 * it was restored from. Those, and only those, go when its map is saved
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
 * binds it to the mindmap kind and keeps the names the rest of main imports.
 * Unlike diagram, a headless export's view still keeps copies and asks on open.
 */
import { app, dialog } from 'electron'
import type { RecoveryStore } from '@seuoffice/electron-utils'
import { createBinaryViewRecovery } from '@seuoffice/electron-utils/recovery-view'
import { getUiLang } from '@seuoffice/i18n'

export { DONT_SAVE_HOLD_MS } from '@seuoffice/electron-utils/recovery-view'

const recovery = createBinaryViewRecovery({
  kind: 'mindmap',
  untitledExt: '.xmind',
  userDataDir: () => app.getPath('userData'),
  dialog: () => dialog,
  lang: getUiLang,
  respectHeadlessMode: false,
})

/** The shared store over this app's data folder. */
export function mindmapRecoveryStore(): RecoveryStore {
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
