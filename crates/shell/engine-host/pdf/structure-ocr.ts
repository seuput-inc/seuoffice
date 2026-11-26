import type { OcrEngine, OcrRecognition } from '../../../../packages/pdf2docx/src/ocr'

type Page = { widthPt: number; heightPt: number }

/**
 * A run of the pipeline with native OCR for its scanned pages. The pipeline calls its OCR engine
 * synchronously, and native OCR answers by message, so the pipeline runs twice: the first pass
 * collects the renders it asks to recognise, they are recognised, and the second pass is answered
 * from those results, in the same order and for the same renders. A first pass that asks nothing
 * is the result. The renders are deterministic; a second pass that asks for anything else fails
 * the job rather than mixing results.
 *
 * `run` gets the engine for one pass; `progress` is false for the second.
 */
export async function withAnsweredOcr<T>(
  run: (ocr: OcrEngine, progress: boolean) => Promise<T>,
  ask: (png: Uint8Array, page: Page) => Promise<OcrRecognition | null>,
): Promise<T> {
  const asked: { png: Uint8Array; page: Page }[] = []
  const first = await run((png, page) => {
    asked.push({ png: png.slice(), page: { widthPt: page.widthPt, heightPt: page.heightPt } })
    return null
  }, true)
  if (asked.length === 0) return first
  const answers: (OcrRecognition | null)[] = []
  for (const { png, page } of asked) answers.push(await ask(png, page))
  let next = 0
  let diverged = false
  const second = await run((png, page) => {
    const call = next++
    const expected = asked[call]
    if (
      !expected ||
      expected.page.widthPt !== page.widthPt ||
      expected.page.heightPt !== page.heightPt ||
      expected.png.length !== png.length ||
      !expected.png.every((byte, i) => byte === png[i])
    ) {
      diverged = true
      return null
    }
    return answers[call] ?? null
  }, false)
  // the pipeline swallows an engine's throw, so a divergence is reported here
  if (diverged || next !== asked.length) throw new Error('the OCR pass did not repeat its pages')
  return second
}
