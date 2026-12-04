import { RECALC_DATE_1904, RECALC_TOO_LARGE, RECALC_UNREADABLE } from '../shared/recalc-limits'

interface ProtocolReply {
  readonly ok?: boolean
  readonly error?: { readonly code?: string; readonly message?: string }
}

/**
 * A recalc reply as the renderer should read it. The engine answers a workbook it declines for
 * good with the code `recalc_refused`; a refusal that names its reason (the 1904 date system,
 * the size bound) passes as it is, and any other (the importer rejected the model) becomes
 * RECALC_UNREADABLE, which the renderer stops asking on and explains, as after a trap.
 */
export function settleRecalcReply(reply: unknown): unknown {
  const response = reply as ProtocolReply | null
  if (response?.ok !== false || response.error?.code !== 'recalc_refused') return reply
  const message = response.error.message ?? ''
  if (message.includes(RECALC_DATE_1904) || message.includes(RECALC_TOO_LARGE)) return reply
  return { ...response, error: { ...response.error, message: RECALC_UNREADABLE } }
}
