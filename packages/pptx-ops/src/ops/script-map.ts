/**
 * Edit-script → op mapping: the whole script arrives as one IPC and compiles
 * to one atomic transaction. This is surface translation (px→EMU, group-local
 * scale, pt→EMU stroke widths, style patch → font/paragraph ops) — pure and
 * Node-testable; the executor owns validation/rollback/journal.
 */
import type { OpenedPptx } from '@seuoffice/pptx-engine'
import type { ApplyEditScriptOp } from '../types'
import type { Op } from './registry'

import { call } from '../engine'

export function mapScriptOps(opened: OpenedPptx, req: ApplyEditScriptOp): Op[] {
  return call('mapScriptOps', [opened.deck.size.cx, req])
}
