/**
 * The messages a host refuses a recalculation with for the rest of the session. The renderer
 * then stops asking and tells the person why the formula cells keep the file's values.
 */

/**
 * The workbook is past what the formula engine may evaluate here (the web page's memory bound).
 * The engine sends this text too (RECALC_TOO_LARGE in recalc.rs).
 */
export const RECALC_TOO_LARGE = 'The workbook is too large for the formula engine here.'

/** The formula engine stopped on this workbook (its importer refused the file) */
export const RECALC_UNREADABLE = 'The formula engine could not read this workbook.'

/**
 * The workbook counts dates from 1904, which the formula engine does not: every date it computed
 * would be 1462 days off. The engine sends this text (DATE_1904_REFUSAL in recalc.rs).
 */
export const RECALC_DATE_1904 =
  'The formula engine does not calculate workbooks on the 1904 date system.'

/**
 * The message a refusal reaches the renderer with. An engine that declines a workbook for good
 * answers with the code `recalc_refused`: one that names its reason (the 1904 date system, the
 * size bound) passes as it is, any other (the importer rejected the model) becomes
 * RECALC_UNREADABLE, which the renderer stops asking on and explains.
 */
export function refusedRecalcMessage(message: string): string {
  if (message.includes(RECALC_DATE_1904) || message.includes(RECALC_TOO_LARGE)) return message
  return RECALC_UNREADABLE
}
