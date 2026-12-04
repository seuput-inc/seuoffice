import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

import { recalcRefusal } from '../src/renderer/univer-sync'
import { RECALC_DATE_1904, RECALC_TOO_LARGE, RECALC_UNREADABLE } from '../src/shared/recalc-limits'

const engineSource = (file: string) =>
  readFileSync(join(__dirname, '..', 'native', 'xlsx-engine', 'src', file), 'utf8')

describe('recalcRefusal', () => {
  // the desktop's IPC wraps the engine's message; the web passes it as it is
  it('recognizes each refusal however the host wraps it', () => {
    const ipc = (message: string) =>
      `Error invoking remote method 'workbook:recalc': Error: ${message}`
    expect(recalcRefusal(ipc(RECALC_DATE_1904))).toBe('appRecalcDate1904')
    expect(recalcRefusal(RECALC_DATE_1904)).toBe('appRecalcDate1904')
    expect(recalcRefusal(RECALC_TOO_LARGE)).toBe('appRecalcTooLarge')
    expect(recalcRefusal(RECALC_UNREADABLE)).toBe('appRecalcUnreadable')
    expect(recalcRefusal('xlsx engine is busy with another recalculation')).toBeNull()
  })

  it('reads the refusals the engine sends', () => {
    expect(engineSource('recalc.rs')).toContain(`"${RECALC_DATE_1904}"`)
    expect(engineSource('recalc.rs')).toContain(`"${RECALC_TOO_LARGE}"`)
  })
})
