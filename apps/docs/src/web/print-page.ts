import { PrintBlockedError, printPage } from '@seuoffice/web-platform'
import { clearPrintZoom } from '../renderer/print-zoom'
import { PRINT_BLOCKED_ERROR, type PrintPaper } from '../shared/ipc'

const TWIPS_PER_INCH = 1440

/**
 * The print page box for the document's own paper: a sheet printed on another size splits or
 * shrinks. Zero margins, as the desktop print: the page's own padding carries the margins.
 * A size outside 0.1in..50in (a malformed section size) keeps the printer's paper.
 */
export function printPageRule(paper?: PrintPaper): string {
  const w = (paper?.widthTwips ?? 0) / TWIPS_PER_INCH
  const h = (paper?.heightTwips ?? 0) / TWIPS_PER_INCH
  const valid = (n: number) => Number.isFinite(n) && n >= 0.1 && n <= 50
  const size = valid(w) && valid(h) ? ` size: ${+w.toFixed(4)}in ${+h.toFixed(4)}in;` : ''
  return `@page {${size} margin: 0; }`
}

/**
 * The desktop's `docs:print` on the page: the browser prints this page, whose print stylesheet
 * leaves only the pagination preview's sheets (the print dialog marks the ones to skip). The
 * browser takes no print scale, so the preview's print zoom, which the desktop undoes with the
 * job's scale, is dropped instead. A printer picked in the app's dialog cannot be reached from
 * a page: the job always goes through the browser's dialog, and a closed dialog counts as
 * printed because the browser does not tell the two apart.
 */
export async function printDocsPage(paper?: PrintPaper): Promise<{ ok: boolean; error?: string }> {
  clearPrintZoom()
  const style = document.createElement('style')
  style.dataset.webPrintPage = ''
  style.textContent = printPageRule(paper)
  document.head.appendChild(style)
  try {
    await printPage()
    return { ok: true }
  } catch (error) {
    if (error instanceof PrintBlockedError) return { ok: false, error: PRINT_BLOCKED_ERROR }
    return { ok: false, error: error instanceof Error ? error.message : String(error) }
  } finally {
    style.remove()
  }
}
