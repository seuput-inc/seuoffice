// The Electron app's code path for the PDF structure job, timed on the scanned PDF of the OCR
// scenario (pdf-ocr) in the same runner job: Electron's structure utility process loads PDFium,
// takes the platform's OCR helper (spawnSync, one page at a time) and runs extractDocumentTree.
// This does the same in Node with the helper the Tauri app ships, so the two runs differ only in
// the shell. Run from the repository root:
//
//   node --import tsx crates/shell/e2e/ocr-baseline.mts <scanned.pdf> <ocr helper> <out.json>
//
// Writes `{ ms, statuses, text, helper }`: ms covers loading PDFium and the tree job, as one
// job of the utility process does (its process start is not counted); text is page 1's blocks.

import { readFileSync, writeFileSync } from 'node:fs'
import { extractDocumentTree } from '../../../packages/pdf-structure/src/tree/extract'
import {
  createVisionOcrEngine,
  createWindowsOcrEngine,
} from '../../../packages/pdf2docx/src/ocr-vision'
import { loadPdfium } from '../../../packages/pdf2docx/tests/helpers/wasm'

const [pdfPath, helper, out] = process.argv.slice(2)
if (!pdfPath || !helper || !out) {
  console.error('usage: ocr-baseline.mts <scanned.pdf> <ocr helper> <out.json>')
  process.exit(64)
}

/** Every string a block carries as text, in order. */
function textOf(value: unknown): string[] {
  if (Array.isArray(value)) return value.flatMap(textOf)
  if (!value || typeof value !== 'object') return []
  const record = value as Record<string, unknown>
  const own = record.kind === 'text' && typeof record.text === 'string' ? [record.text] : []
  return [
    ...own,
    ...Object.entries(record)
      .filter(([key]) => key !== 'text' && key !== 'regions')
      .flatMap(([, item]) => textOf(item)),
  ]
}

const bytes = new Uint8Array(readFileSync(pdfPath))
const create = process.platform === 'darwin' ? createVisionOcrEngine : createWindowsOcrEngine
const ocr = create(helper)
if (!ocr) {
  writeFileSync(out, `${JSON.stringify({ error: `the OCR helper is not usable: ${helper}` })}\n`)
  process.exit(0)
}
const start = performance.now()
const pdfium = await loadPdfium()
const { tree } = await extractDocumentTree(bytes, { pdfium, ocr })
const ms = performance.now() - start
const result = {
  ms,
  statuses: tree.pages.map((page) => page.status),
  text: tree.blocks
    .filter((block) => block.page === 1)
    .flatMap(textOf)
    .join(' '),
  helper,
}
writeFileSync(out, `${JSON.stringify(result)}\n`)
console.log(JSON.stringify(result))
