import { refusedRecalcMessage } from '../shared/recalc-limits'

interface ProtocolReply {
  readonly ok?: boolean
  readonly error?: { readonly code?: string; readonly message?: string }
}

/** A recalc reply as the renderer should read it: a refusal carries refusedRecalcMessage */
export function settleRecalcReply(reply: unknown): unknown {
  const response = reply as ProtocolReply | null
  if (response?.ok !== false || response.error?.code !== 'recalc_refused') return reply
  const message = refusedRecalcMessage(response.error.message ?? '')
  return message === response.error.message
    ? reply
    : { ...response, error: { ...response.error, message } }
}
