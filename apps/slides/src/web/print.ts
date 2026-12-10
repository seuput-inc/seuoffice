import { PrintBlockedError, printHtmlDocument } from '@seuoffice/web-platform'
import { PRINT_BLOCKED_ERROR, type PrintSlidesOp } from '../shared/ipc'
import { buildPrintDocumentHtml } from '../shared/print-html'

/**
 * The desktop's print window, on the page: the rendered slides laid out by the same print
 * document the desktop prints (one slide per sheet at the slide's ratio, or handouts and notes
 * pages) go to the browser's print dialog. A printer picked in the app's dialog cannot be
 * reached from a page, so the job always goes through the browser's dialog. The browser does
 * not tell a printed job from a canceled one, so a closed dialog counts as printed.
 */
export async function printSlidesOnPage(
  op: PrintSlidesOp,
): Promise<{ ok: boolean; error?: string }> {
  const html = buildPrintDocumentHtml({
    srcs: op.pngsBase64.map((b64) => `data:image/png;base64,${b64}`),
    ratio: op.widthPx / op.heightPx,
    layout: op.layout ?? 'full',
    ...(op.notes ? { notes: op.notes } : {}),
    ...(op.orientation ? { orientation: op.orientation } : {}),
    ...(op.order ? { order: op.order } : {}),
    ...(op.frame ? { frame: true } : {}),
  })
  try {
    await printHtmlDocument(html)
    return { ok: true }
  } catch (error) {
    if (error instanceof PrintBlockedError) return { ok: false, error: PRINT_BLOCKED_ERROR }
    return { ok: false, error: error instanceof Error ? error.message : String(error) }
  }
}
