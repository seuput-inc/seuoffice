// The scanned PDF of the OCR scenario (pdf-ocr): ten pages of printed English text, rasterised
// by PDFium at 3 px/pt and put back as the only content of new pages, so no page has a text layer
// and the words come back only through OCR. Ten pages make the job's time mostly recognition,
// as decision 0041 measured it, rather than the fixed cost of starting one. Run from the
// repository root:
//
//   node --import tsx crates/shell/e2e/scanned-pdf.mts <out.pdf>

import { writeFileSync } from 'node:fs'
import { PDFDocument, StandardFonts } from 'pdf-lib'
import { renderPageByIndexPng, withPdfDocument } from '../../../packages/pdf2docx/src/extract'
import { loadPdfium } from '../../../packages/pdf2docx/tests/helpers/wasm'

/** The lines the page prints; the checker looks for the first. */
export const SCANNED_LINES = [
  'SEUOFFICE OCR CHECK',
  'The quick brown fox jumps over the lazy dog.',
  'Printed text that only optical recognition can read.',
]

const out = process.argv[2]
if (!out) {
  console.error('usage: scanned-pdf.mts <out.pdf>')
  process.exit(64)
}

const printed = await PDFDocument.create()
const font = await printed.embedFont(StandardFonts.Helvetica)
const page = printed.addPage([612, 792])
SCANNED_LINES.forEach((line, i) => page.drawText(line, { x: 72, y: 700 - i * 44, size: 22, font }))
const printedBytes = await printed.save()

const pdfium = await loadPdfium()
const render = withPdfDocument(pdfium, printedBytes, (doc) =>
  renderPageByIndexPng(pdfium, doc, 0, 3),
)
if (!render) throw new Error('PDFium did not render the printed page')
const scanned = await PDFDocument.create()
const image = await scanned.embedPng(render.data)
for (let i = 0; i < 10; i += 1) {
  scanned.addPage([612, 792]).drawImage(image, { x: 0, y: 0, width: 612, height: 792 })
}
writeFileSync(out, await scanned.save())
