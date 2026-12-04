import { describe, expect, it } from 'vitest'

import { recalcRefusal } from '../src/renderer/univer-sync'
import { RECALC_DATE_1904, RECALC_TOO_LARGE } from '../src/shared/recalc-limits'
import { settleRecalcReply } from '../src/web/recalc-reply'

const refused = (message: string) => ({
  version: 1,
  requestId: '7',
  ok: false,
  error: { code: 'recalc_refused', message },
})

/// What the renderer makes of a reply the web client turns into an error
const verdict = (reply: unknown) => {
  const settled = settleRecalcReply(reply) as { ok: boolean; error?: { message: string } }
  return settled.ok ? 'answered' : recalcRefusal(settled.error?.message ?? '')
}

describe('settleRecalcReply', () => {
  // the importer answers through the protocol, not with a trap; the page must stop
  // asking and say why instead of retrying the same file
  it('makes an importer refusal one the renderer stops on', () => {
    expect(verdict(refused('Formula engine import failed: XML Error: Unclosed XML element'))).toBe(
      'appRecalcUnreadable',
    )
  })

  it('keeps a refusal that says its own reason', () => {
    expect(verdict(refused(RECALC_DATE_1904))).toBe('appRecalcDate1904')
    expect(verdict(refused(RECALC_TOO_LARGE))).toBe('appRecalcTooLarge')
  })

  it('leaves answers and failures worth another try as they are', () => {
    const answer = { version: 1, requestId: '1', ok: true, result: { cells: [] } }
    expect(settleRecalcReply(answer)).toBe(answer)
    const failure = {
      version: 1,
      requestId: '2',
      ok: false,
      error: { code: 'workbook_error', message: 'Formula engine rejected an edit: x' },
    }
    expect(settleRecalcReply(failure)).toBe(failure)
  })
})
