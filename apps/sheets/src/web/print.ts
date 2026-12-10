import { PrintBlockedError, printHtmlDocument } from '@seuoffice/web-platform'
import { PRINT_BLOCKED_ERROR, type WorkbookPrintResult } from '../shared/desktop-api'

/**
 * The desktop's print window, on the page: the laid-out print document (paper, margins,
 * gridlines and fills declared by its own CSS) goes to the browser's print dialog. The browser
 * does not tell a printed job from a canceled one, so a closed dialog counts as sent.
 */
export async function printOnPage(html: string): Promise<WorkbookPrintResult> {
  try {
    await printHtmlDocument(html)
    return { ok: true }
  } catch (error) {
    if (error instanceof PrintBlockedError) return { ok: false, error: PRINT_BLOCKED_ERROR }
    return { ok: false, error: error instanceof Error ? error.message : String(error) }
  }
}
