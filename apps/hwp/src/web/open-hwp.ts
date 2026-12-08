import { reportError } from '@seuoffice/web-platform'
import type { WebDocument } from '@seuoffice/web-platform'
import { MAX_HWP_SAVE_BYTES } from '../shared/ipc'
import { prepareOpenedHwp } from '../main/save-fixes'
import type { SaveBase } from '../main/save-fixes'

export interface OpenedHwp {
  bytes: Uint8Array
  /** the file had tracked changes and is given without them */
  trackingDropped: boolean
  /** the file has tracked changes that could not be left out: it is never saved */
  tracked: boolean
  /** the file could not be read here (the compound-file gate refused it): it is never saved over */
  unverified: boolean
  /** what a save corrects against; empty unless the document was opened to be saved */
  base: SaveBase
}

/**
 * The open half of the desktop `readFile` handler (hwp-main.ts) without permission checks,
 * recovery and disk reads. `forSave` keeps the section tails and field kinds a save puts
 * back, read from the bytes the editor gets, as the desktop keeps them per view.
 */
export function openHwpFromBytes(doc: WebDocument, forSave: boolean): OpenedHwp | null {
  if (doc.bytes.byteLength > MAX_HWP_SAVE_BYTES) {
    reportError('too_large', 'hwp: file is too large to open')
    return null
  }
  return prepareOpenedHwp(doc.bytes, forSave)
}
