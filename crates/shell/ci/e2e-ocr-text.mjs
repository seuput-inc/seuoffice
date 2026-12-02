// Child of e2e-disk.mjs: renders a PDF with PDFium and runs the platform native OCR helper
// (macOS Vision / Windows.Media.Ocr) over its pages, printing one JSON line `{ ok, text }` or
// `{ ok, error }`. Used only when an OS print driver (such as Microsoft Print to PDF on Windows)
// converts glyphs to vector outlines without an embedded /Font text map.
//
//   node --conditions=seuoffice-source --import tsx crates/shell/ci/e2e-ocr-text.mjs <file>

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const REPO_ROOT = resolve(here, '../../..')
const file = process.argv[2]

function print(result) {
  process.stdout.write(`${JSON.stringify(result)}\n`)
}

function findOcrHelper() {
  const candidates = []
  if (process.env.SEUOFFICE_OCR_HELPER) candidates.push(process.env.SEUOFFICE_OCR_HELPER)
  if (process.env.SHELL_BIN) {
    const dir = dirname(process.env.SHELL_BIN)
    candidates.push(
      process.platform === 'win32'
        ? join(dir, 'resources', 'ocr', 'win-ocr.exe')
        : join(dir, '..', 'Resources', 'ocr', 'vision-ocr'),
    )
  }
  candidates.push(
    join(
      REPO_ROOT,
      'packages',
      'pdf2docx',
      'ocr-helper',
      process.platform === 'win32' ? 'win-ocr.exe' : 'vision-ocr',
    ),
  )
  return candidates.find((candidate) => existsSync(candidate)) ?? null
}

if (!file) {
  print({ ok: false, unavailable: true, error: 'missing PDF path argument' })
  process.exit(0)
}

const helper = findOcrHelper()
if (!helper) {
  print({ ok: false, unavailable: true, error: 'no platform OCR helper binary found' })
  process.exit(0)
}

try {
  const [
    { createVisionOcrEngine, createWindowsOcrEngine },
    { loadPdfium },
    { renderPageByIndexPng },
    { withPdfDocument },
  ] = await Promise.all([
    import('../../../packages/pdf2docx/src/ocr-vision.ts'),
    import('../../../packages/pdf2docx/tests/helpers/wasm.ts'),
    import('../../../packages/pdf2docx/src/extract/index.ts'),
    import('../../../packages/pdf2docx/src/extract/pdfium.ts'),
  ])
  const create = process.platform === 'darwin' ? createVisionOcrEngine : createWindowsOcrEngine
  const ocr = create(helper, ['en-US']) ?? create(helper)
  if (!ocr) {
    print({ ok: false, unavailable: true, error: `the OCR helper is not usable: ${helper}` })
    process.exit(0)
  }
  const bytes = new Uint8Array(readFileSync(file))
  const pdfium = await loadPdfium()
  const lines = withPdfDocument(pdfium, bytes, (doc) => {
    const pages = pdfium._FPDF_GetPageCount(doc)
    const collected = []
    for (let i = 0; i < pages; i += 1) {
      const render = renderPageByIndexPng(pdfium, doc, i, 3)
      if (!render) continue
      const recognition = ocr(render.data, {
        widthPt: render.pixelWidth,
        heightPt: render.pixelHeight,
      })
      if (!recognition) continue
      for (const line of recognition.lines) {
        if (line.text) collected.push(line.text)
      }
    }
    return collected
  })
  print({ ok: true, text: lines.join('\n') })
} catch (error) {
  print({ ok: false, error: error instanceof Error ? error.message : String(error) })
}
process.exit(0)
