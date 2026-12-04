/**
 * The messages a host refuses a recalculation with for the rest of the session. The renderer
 * then stops asking and tells the person why the formula cells keep the file's values.
 */

/** The workbook is past what the formula engine may evaluate here (the web page's memory bound) */
export const RECALC_TOO_LARGE = 'The workbook is too large for the formula engine here.'

/** The formula engine stopped on this workbook (its importer refused the file) */
export const RECALC_UNREADABLE = 'The formula engine could not read this workbook.'
