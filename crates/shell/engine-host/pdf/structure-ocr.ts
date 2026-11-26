import type { OcrEngine, OcrRecognition } from '../../../../packages/pdf2docx/src/ocr'

type Page = { widthPt: number; heightPt: number }

/**
 * A run of the pipeline with native OCR for its scanned pages. The pipeline calls its OCR engine
 * synchronously, and native OCR answers by message, so the pipeline runs twice: the first pass
 * collects the renders it asks to recognise, they are recognised, and the second pass is answered
 * from those results, in the same order and for the same renders. A first pass that asks nothing
 * is the result. A page whose recognition failed throws in the second pass, where the pipeline
 * keeps that page's fallback as it does for a failing engine. The renders are deterministic; a
 * second pass that asks for anything else fails the job rather than mixing results.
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
  const answers: ({ ok: true; value: OcrRecognition | null } | { ok: false; error: unknown })[] = []
  for (const { png, page } of asked) {
    try {
      answers.push({ ok: true, value: await ask(png, page) })
    } catch (error) {
      answers.push({ ok: false, error })
    }
  }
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
    const answer = answers[call]
    if (!answer) return null
    if (!answer.ok) throw answer.error
    return answer.value
  }, false)
  // the pipeline swallows an engine's throw, so a divergence is reported here
  if (diverged || next !== asked.length) throw new Error('the OCR pass did not repeat its pages')
  return second
}
