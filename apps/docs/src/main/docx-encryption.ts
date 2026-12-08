/**
 * Password-protected (ECMA-376 encrypted) docx support. The single integration
 * point for the third-party crypto implementation (officecrypto-tool): if it
 * ever needs replacing, only this module changes.
 *
 * An encrypted docx is not a zip: Word/WPS repackage it as a CFB (OLE2)
 * container holding an EncryptionInfo stream (parameters) and an
 * EncryptedPackage stream (the ciphertext of the real docx zip). Both apps
 * write the same MS-OFFCRYPTO formats (Standard = AES-128/SHA-1, Agile =
 * AES-256/SHA-512), and both open either — so we decrypt both and re-encrypt
 * with Agile, matching Word 2013+ defaults.
 */
import { assertCompoundFile, hasOle2Signature } from '@seuoffice/compound-file'
import officeCrypto from 'officecrypto-tool'
import {
  DocxDecryptError,
  docPasswordFor,
  docxOpenKind,
  isDiskEncrypted,
} from './docx-encryption-core'

export {
  DocxDecryptError,
  commitDocPasswordSave,
  currentDocPasswordIntentRevision,
  discardDocPasswordIntents,
  docPasswordFor,
  docxOpenKind,
  forgetDocPasswords,
  isCfbFile,
  isDiskEncrypted,
  isEncryptedDocx,
  markDiskEncrypted,
  rememberDocPassword,
  renameDocPassword,
  setDocPassword,
  snapshotDocPassword,
  type DecryptFailReason,
  type DocPasswordSaveSnapshot,
} from './docx-encryption-core'

/**
 * Decrypt an encrypted docx into plain zip bytes. Throws DocxDecryptError with
 * reason 'wrong-password' (verifier mismatch — reprompt) or 'unsupported'
 * (exotic scheme, e.g. WPS account encryption or Extensible encryption, or a
 * damaged container).
 */
export async function decryptDocx(bytes: Buffer, password: string): Promise<Buffer> {
  try {
    // The library reads a compound file with cfb on its own, and cfb follows a
    // looping sector chain until memory runs out: the shared gate refuses such
    // a file first, with a CompoundFileError. Bytes without the OLE2 signature
    // are not the gate's to judge and reach the library as they always did.
    if (hasOle2Signature(bytes)) assertCompoundFile(bytes)
    return await officeCrypto.decrypt(bytes, { password })
  } catch (err) {
    const message = String((err as Error)?.message ?? err)
    if (message.includes('password is incorrect')) {
      throw new DocxDecryptError('wrong-password', message)
    }
    throw new DocxDecryptError('unsupported', message)
  }
}

/** Re-encrypt plain docx zip bytes with ECMA-376 Agile (Word 2013+ default). */
export function encryptDocx(bytes: Buffer, password: string): Buffer {
  return officeCrypto.encrypt(bytes, { password })
}

/**
 * Prepare crash-recovery bytes using only the password for the current disk
 * file. Returning null for an encrypted file with missing state is deliberate:
 * skipping a recovery tick is safer than ever writing its plaintext.
 */
export function prepareRecoveryDocx(
  wcId: number,
  filePath: string,
  plainBytes: Buffer,
): Buffer | null {
  if (!isDiskEncrypted(wcId, filePath)) return plainBytes
  const password = docPasswordFor(wcId, filePath)
  return password ? encryptDocx(plainBytes, password) : null
}

/** Decrypt an encrypted recovery copy with the current disk password. */
export async function decryptRecoveryCopy(
  wcId: number,
  filePath: string,
  bytes: Buffer,
): Promise<Buffer> {
  // a damaged copy goes on to the decryption, which refuses it: it is not a document to return
  if (docxOpenKind(bytes) === 'plain') return bytes
  const password = docPasswordFor(wcId, filePath)
  if (!password) {
    throw new DocxDecryptError('unsupported', 'missing password for encrypted recovery copy')
  }
  return decryptDocx(bytes, password)
}
