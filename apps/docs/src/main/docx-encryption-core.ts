/**
 * Lightweight ECMA-376 encryption detection and per-renderer password state.
 * Kept free of `officecrypto-tool` so opening and saving plain (unencrypted)
 * documents in the browser never pulls in the crypto/CFB runtime bundle.
 */
import { assertCompoundFile } from '@seuoffice/compound-file'

const CFB_MAGIC = Buffer.from([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1])
const ENCRYPTED_STREAM_UTF16 = Buffer.from('EncryptedPackage', 'utf16le')

/** CFB (OLE2) container magic — for a .docx path this means "encrypted" (plain docx is a zip) */
export function isCfbFile(bytes: Buffer): boolean {
  return bytes.length >= 8 && bytes.subarray(0, 8).equals(CFB_MAGIC)
}

/**
 * How the open path takes the bytes of a .docx path:
 * - `encrypted`: an ECMA-376 encrypted OOXML file, a compound file that names an
 *   EncryptedPackage stream. It opens with its password.
 * - `damaged`: a compound file whose container the shared gate refuses. No password opens
 *   it, whatever stream names its bytes hold, so it is not a protected document.
 * - `plain`: everything else, handed on as it is (a docx is a zip; a sound compound file
 *   without an encrypted package is a legacy .doc under the wrong name).
 * The gate only runs behind the OLE2 signature: other bytes cost one comparison.
 */
export function docxOpenKind(bytes: Buffer): 'plain' | 'encrypted' | 'damaged' {
  if (!isCfbFile(bytes)) return 'plain'
  try {
    assertCompoundFile(bytes)
  } catch {
    return 'damaged'
  }
  return bytes.includes(ENCRYPTED_STREAM_UTF16) ? 'encrypted' : 'plain'
}

/** ECMA-376 encrypted OOXML: a sound compound file with an EncryptedPackage stream. */
export function isEncryptedDocx(bytes: Buffer): boolean {
  return docxOpenKind(bytes) === 'encrypted'
}

export type DecryptFailReason = 'wrong-password' | 'unsupported'

export class DocxDecryptError extends Error {
  readonly reason: DecryptFailReason
  constructor(reason: DecryptFailReason, message: string) {
    super(message)
    this.reason = reason
  }
}

// ── In-memory password state, keyed per renderer + file path.
// Never persisted: a relaunch re-prompts, exactly like Word/WPS. ──

/** Password that can decrypt the bytes currently on disk. */
const diskPasswords = new Map<number, Map<string, string>>()

interface PasswordIntent {
  password: string | null
  revision: number
}

/** Desired password for the next successful save of an existing document. */
const desiredPasswords = new Map<number, Map<string, PasswordIntent>>()
/** Desired password for the next successful save of a pathless document. */
const pendingNewDocPasswords = new Map<number, PasswordIntent>()
let nextIntentRevision = 1

/** paths whose on-disk bytes are currently encrypted (tracked at open/save time:
 *  deterministic, unlike probing the file, which can transiently fail) */
const diskEncryptedPaths = new Map<number, Set<string>>()

function setDiskPassword(wcId: number, filePath: string, password: string | null): void {
  const forWc = diskPasswords.get(wcId) ?? new Map<string, string>()
  if (password) forWc.set(filePath, password)
  else forWc.delete(filePath)
  if (forWc.size > 0) diskPasswords.set(wcId, forWc)
  else diskPasswords.delete(wcId)
}

/** Record the current on-disk password (null when the opened file is plain). */
export function rememberDocPassword(wcId: number, filePath: string, password: string | null): void {
  setDiskPassword(wcId, filePath, password)
}

/** Password for the bytes currently on disk, or null for plain documents. */
export function docPasswordFor(wcId: number, filePath: string | null | undefined): string | null {
  if (!filePath) return null
  return diskPasswords.get(wcId)?.get(filePath) ?? null
}

/**
 * Record the user's desired password for the next save. This deliberately does
 * not alter the password for the current on-disk bytes: recovery copies and
 * reopen must keep using that password until a save actually lands.
 */
export function setDocPassword(
  wcId: number,
  filePath: string | null,
  password: string | null,
): void {
  const intent = { password, revision: nextIntentRevision++ }
  if (filePath) {
    const forWc = desiredPasswords.get(wcId) ?? new Map<string, PasswordIntent>()
    forWc.set(filePath, intent)
    desiredPasswords.set(wcId, forWc)
    return
  }
  pendingNewDocPasswords.set(wcId, intent)
}

/** Capture a cutoff before document-swap cleanup is queued behind an in-flight save. */
export function currentDocPasswordIntentRevision(): number {
  return nextIntentRevision - 1
}

/**
 * The renderer accepted a different document. Discard only intents that
 * existed at the captured cutoff; a password chosen for the replacement
 * document while cleanup waits behind a save must survive.
 */
export function discardDocPasswordIntents(
  wcId: number,
  throughRevision = Number.MAX_SAFE_INTEGER,
): void {
  const forWc = desiredPasswords.get(wcId)
  if (forWc) {
    for (const [path, intent] of forWc) {
      if (intent.revision <= throughRevision) forWc.delete(path)
    }
    if (forWc.size === 0) desiredPasswords.delete(wcId)
  }
  const pending = pendingNewDocPasswords.get(wcId)
  if (pending && pending.revision <= throughRevision) pendingNewDocPasswords.delete(wcId)
}

export interface DocPasswordSaveSnapshot {
  readonly sourcePath: string | null
  readonly password: string | null
  readonly intentRevision: number | null
}

/**
 * Snapshot the effective desired state before a save starts. A failed write
 * leaves the snapshot uncommitted, while a successful write commits exactly
 * these bytes without consuming a newer intent recorded during the await.
 */
export function snapshotDocPassword(
  wcId: number,
  filePath: string | null,
): DocPasswordSaveSnapshot {
  const intent = filePath
    ? desiredPasswords.get(wcId)?.get(filePath)
    : pendingNewDocPasswords.get(wcId)
  return {
    sourcePath: filePath,
    password: intent ? intent.password : docPasswordFor(wcId, filePath),
    intentRevision: intent?.revision ?? null,
  }
}

/**
 * Commit password state only after the atomic file write succeeds. Save As and
 * first-save move a newer concurrent intent to the new path so it remains the
 * desired state for the following save. Returns whether such an intent remains.
 */
export function commitDocPasswordSave(
  wcId: number,
  snapshot: DocPasswordSaveSnapshot,
  savedPath: string,
): boolean {
  setDiskPassword(wcId, savedPath, snapshot.password)
  markDiskEncrypted(wcId, savedPath, snapshot.password !== null)

  const sourcePath = snapshot.sourcePath
  const forWc = desiredPasswords.get(wcId) ?? new Map<string, PasswordIntent>()

  if (sourcePath === null) {
    const current = pendingNewDocPasswords.get(wcId)
    // The target may have stale state from an older document opened in this
    // renderer. Its new baseline is the just-written snapshot.
    forWc.delete(savedPath)
    if (current?.revision === snapshot.intentRevision) {
      pendingNewDocPasswords.delete(wcId)
    } else if (current) {
      pendingNewDocPasswords.delete(wcId)
      forWc.set(savedPath, current)
    }
  } else if (sourcePath === savedPath) {
    const current = forWc.get(sourcePath)
    if (current?.revision === snapshot.intentRevision) forWc.delete(sourcePath)
  } else {
    const current = forWc.get(sourcePath)
    forWc.delete(sourcePath)
    forWc.delete(savedPath)
    if (current && current.revision !== snapshot.intentRevision) {
      forWc.set(savedPath, current)
    }
  }

  if (forWc.size > 0) desiredPasswords.set(wcId, forWc)
  else desiredPasswords.delete(wcId)
  return forWc.has(savedPath)
}

/** File renamed on disk: keep disk and desired state reachable under the new path. */
export function renameDocPassword(wcId: number, oldPath: string, newPath: string): void {
  const forWc = diskPasswords.get(wcId)
  const password = forWc?.get(oldPath)
  if (forWc && password !== undefined) {
    forWc.delete(oldPath)
    forWc.set(newPath, password)
  }
  const desiredForWc = desiredPasswords.get(wcId)
  const desired = desiredForWc?.get(oldPath)
  if (desiredForWc && desired) {
    desiredForWc.delete(oldPath)
    desiredForWc.set(newPath, desired)
  }
  const encSet = diskEncryptedPaths.get(wcId)
  if (encSet?.delete(oldPath)) encSet.add(newPath)
}

/**
 * Record whether the file's on-disk bytes are encrypted; called wherever the
 * main process learns the on-disk state (open, and after every save). Recovery
 * copies key off this: they are only encrypted when the on-disk original is,
 * so a post-crash reopen (which can only ever obtain the on-disk file's
 * password) can always decrypt them.
 */
export function markDiskEncrypted(wcId: number, filePath: string, encrypted: boolean): void {
  const forWc = diskEncryptedPaths.get(wcId) ?? new Set<string>()
  if (encrypted) forWc.add(filePath)
  else forWc.delete(filePath)
  diskEncryptedPaths.set(wcId, forWc)
}

/** The file's on-disk bytes are encrypted (as last opened/saved by this renderer). */
export function isDiskEncrypted(wcId: number, filePath: string): boolean {
  return diskEncryptedPaths.get(wcId)?.has(filePath) ?? false
}

/** Renderer torn down (tab closed): its passwords must not outlive it. */
export function forgetDocPasswords(wcId: number): void {
  diskPasswords.delete(wcId)
  desiredPasswords.delete(wcId)
  pendingNewDocPasswords.delete(wcId)
  diskEncryptedPaths.delete(wcId)
}
