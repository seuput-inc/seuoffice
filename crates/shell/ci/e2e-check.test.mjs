// Unit tests of the gate=e2e checker on synthetic e2e.jsonl inputs and files built here.
//   cd crates/shell/ci && npx vitest run e2e-check.test.mjs

import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { deflateRawSync, deflateSync } from 'node:zlib'
import CFB from 'cfb'
import JSZip from 'jszip'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { bigWorkbook, mindMap, multiPagePdf } from '../e2e/make-fixtures.mjs'
import { render } from '../e2e/render-scenario.mjs'
import { drawioText, hwpBinaryText, independentText, xmlText } from './e2e-disk.mjs'
import {
  CHECKS,
  coeditCheck,
  exitCodeOf,
  formatRow,
  loadRun,
  markdown,
  parseJsonl,
  realIo,
  runChecks,
  summary,
} from './e2e-check.mjs'

let root
beforeEach(() => {
  root = fs.mkdtempSync(path.join(os.tmpdir(), 'e2e-check-'))
})
afterEach(() => {
  fs.rmSync(root, { recursive: true, force: true })
})

const engineFinds = (text) => async () => ({ ok: true, text })
const engineGone = async () => ({ ok: false, unavailable: true, error: 'tsx is not installed' })

/** A real PNG with `colors` distinct stripes (decodePng does not verify checksums). */
function png(width, height, colors) {
  const rows = []
  for (let y = 0; y < height; y += 1) {
    const row = Buffer.alloc(1 + width * 3)
    for (let x = 0; x < width; x += 1) {
      const shade = Math.floor((x * colors) / width) * 20
      row.set([shade, 255 - shade, 128], 1 + x * 3)
    }
    rows.push(row)
  }
  const chunk = (type, body) => {
    const head = Buffer.alloc(8)
    head.writeUInt32BE(body.length, 0)
    head.write(type, 4, 'latin1')
    return Buffer.concat([head, body, Buffer.alloc(4)])
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.set([8, 2, 0, 0, 0], 8)
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(Buffer.concat(rows))),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

async function docx(text) {
  const zip = new JSZip()
  zip.file(
    'word/document.xml',
    `<w:document><w:body><w:p><w:r><w:t>${text.slice(0, 5)}</w:t></w:r><w:r><w:t>${text.slice(5)}</w:t></w:r></w:p></w:body></w:document>`,
  )
  return zip.generateAsync({ type: 'nodebuffer' })
}

/** The scenario's steps as the checker expects to meet them, and a log of `done` records. */
function layout(name, { steps, records, exit = 0, files = {}, shots = {} }) {
  const dir = path.join(root, name)
  fs.mkdirSync(path.join(dir, 'out'), { recursive: true })
  fs.mkdirSync(path.join(dir, 'work'), { recursive: true })
  fs.writeFileSync(path.join(dir, 'scenario.json'), JSON.stringify({ steps }))
  if (records) {
    fs.writeFileSync(
      path.join(dir, 'out', 'e2e.jsonl'),
      records.map((record) => JSON.stringify(record)).join('\n') + '\n',
    )
  }
  if (exit !== null) fs.writeFileSync(path.join(dir, 'exit-code.txt'), `${exit}\n`)
  for (const [file, content] of Object.entries(files))
    fs.writeFileSync(path.join(dir, 'work', file), content)
  for (const [file, content] of Object.entries(shots))
    fs.writeFileSync(path.join(dir, 'out', file), content)
  return dir
}

const ok = (step, op, extra = {}) => ({ step, op, ok: true, ms: 10, ...extra })

const DOCS_STEPS = [
  { op: 'open', path: 'x' },
  { op: 'type', text: 'SEU-E2E-docs' },
  { op: 'query', as: 'docs-before', js: '1' },
  { op: 'query', as: 'docs-after', js: '1' },
  { op: 'exportPdf', path: 'x' },
  { op: 'screenshot', name: 'docs-after' },
  { op: 'waitReady', timeoutMs: 1 },
  { op: 'query', as: 'export-status', js: '1' },
  { op: 'query', as: 'export-tab', js: '1' },
]
/** The exported PDF's tab came up: no failed export on the page, and the page is the viewer's */
const PDF_TAB = [
  ok(6, 'waitReady'),
  ok(7, 'query', { value: '' }),
  ok(8, 'query', { value: 'genoffice-app-pdf://localhost/index.html' }),
]
const DOCS_RECORDS = [
  ok(0, 'open'),
  ok(1, 'type'),
  ok(2, 'query', { value: 'Hello SEU-E2E-docs world' }),
  ok(3, 'query', { value: 'SEU-E2E-docs' }),
  ok(4, 'exportPdf'),
  ok(5, 'screenshot'),
  ...PDF_TAB,
]
const docsChecks = CHECKS.filter((check) => check.scenario === 'docs-edit')
const rowsOf = (rows) => Object.fromEntries(rows.map((row) => [row.id, row]))

async function docsRun(overrides = {}) {
  const records = overrides.records ?? DOCS_RECORDS
  layout('docs-edit', {
    steps: DOCS_STEPS,
    records,
    exit: overrides.exit ?? 0,
    files: {
      'docs.docx': await docx('SEU-E2E-docs'),
      'docs-export.pdf': await multiPagePdf(1),
    },
    shots: { 'docs-after.png': png(320, 240, 12) },
  })
  const io = { ...realIo, engineText: overrides.engine ?? engineFinds('SEU-E2E-docs') }
  return runChecks({ root, scenarios: ['docs-edit'], io, repoRoot: root, checks: docsChecks })
}

describe('a scenario that did everything', () => {
  it('passes every check, with evidence', async () => {
    const rows = await docsRun()
    expect(rows.map((row) => row.status)).toEqual(Array(rows.length).fill('PASS'))
    const byId = rowsOf(rows)
    expect(byId['docs-edit/run'].evidence).toMatch(/9 steps ran/)
    expect(byId['docs-edit/query:export-status'].evidence).toMatch(/= ""$/)
    expect(byId['docs-edit/query:export-tab'].evidence).toMatch(/contains .*genoffice-app-pdf/)
    expect(byId['docs-edit/disk:docs.docx'].evidence).toMatch(
      /independent read found .*SEU-E2E-docs.*repo parser found it too/,
    )
    expect(byId['docs-edit/pdf:docs-export.pdf'].evidence).toMatch(/1 page/)
    expect(byId['docs-edit/screenshot:docs-after'].evidence).toMatch(/320x240, 12 distinct/)
    expect(exitCodeOf(rows)).toBe(0)
  })

  it('accepts Korean text composed in a decomposed form', async () => {
    layout('docs-ime', {
      steps: [{ op: 'query', as: 'ime-before', js: '1' }],
      records: [ok(0, 'query', { value: '한글'.normalize('NFD') })],
    })
    const rows = await runChecks({
      root,
      scenarios: ['docs-ime'],
      io: realIo,
      repoRoot: root,
      checks: CHECKS.filter((check) => check.scenario === 'docs-ime' && check.as === 'ime-before'),
    })
    expect(rows[1].status).toBe('PASS')
  })
})

describe('what makes a check FAIL', () => {
  it('a renderer that does not show the typed text', async () => {
    const rows = await docsRun({
      records: [
        ok(0, 'open'),
        ok(1, 'type'),
        ok(2, 'query', { value: 'only the old text' }),
        ok(3, 'query', { value: 'SEU-E2E-docs' }),
        ok(4, 'exportPdf'),
        ok(5, 'screenshot'),
        ...PDF_TAB,
      ],
    })
    const byId = rowsOf(rows)
    expect(byId['docs-edit/query:docs-before'].status).toBe('FAIL')
    expect(byId['docs-edit/query:docs-before'].evidence).toMatch(
      /lacks "SEU-E2E-docs".*only the old text/,
    )
    expect(byId['docs-edit/query:docs-after'].status).toBe('PASS')
    expect(exitCodeOf(rows)).toBe(1)
  })

  it('a missing step, and the checks that needed it', async () => {
    const rows = await docsRun({ records: [ok(0, 'open'), ok(1, 'type')], exit: 3 })
    const byId = rowsOf(rows)
    expect(byId['docs-edit/run'].status).toBe('FAIL')
    expect(byId['docs-edit/run'].evidence).toMatch(/missing steps 2\.\.8 \(2 of 9 records\)/)
    expect(byId['docs-edit/run'].evidence).toMatch(/exit status 3 \(a step could not run\)/)
    expect(byId['docs-edit/query:docs-after'].status).toBe('FAIL')
    expect(byId['docs-edit/query:docs-after'].evidence).toMatch(/step 3 never ran/)
    expect(exitCodeOf(rows)).toBe(1)
  })

  it('a step that ran and failed', async () => {
    const rows = await docsRun({
      records: [
        ok(0, 'open'),
        ok(1, 'type'),
        { step: 2, op: 'query', ok: false, ms: 5, error: 'ReferenceError: nope' },
        ok(3, 'query', { value: 'SEU-E2E-docs' }),
        ok(4, 'exportPdf'),
        ok(5, 'screenshot'),
        ...PDF_TAB,
      ],
    })
    const byId = rowsOf(rows)
    expect(byId['docs-edit/run'].evidence).toMatch(/step 2 query failed: ReferenceError: nope/)
    expect(byId['docs-edit/query:docs-before'].evidence).toMatch(/failed: ReferenceError/)
  })

  it('an export whose page says it failed, or whose PDF never got its tab', async () => {
    const status = 'docs-edit/query:export-status'
    const tab = 'docs-edit/query:export-tab'
    const said = '— PDF export failed: Error: The saved document view is not open'
    const rows = await docsRun({
      records: [
        ...DOCS_RECORDS.slice(0, 6),
        { step: 6, op: 'waitReady', ok: false, ms: 60000, error: 'the active tab was not ready' },
        ok(7, 'query', { value: said }),
        ok(8, 'query', { value: 'genoffice-app-docs://localhost/index.html?mode=tab' }),
      ],
    })
    const byId = rowsOf(rows)
    expect(byId['docs-edit/run'].evidence).toMatch(/step 6 waitReady failed/)
    expect(byId[status].status).toBe('FAIL')
    expect(byId[status].evidence).toContain('PDF export failed')
    expect(byId[tab].status).toBe('FAIL')
    expect(byId[tab].evidence).toMatch(/lacks "genoffice-app-pdf".*genoffice-app-docs/)
    // the file itself was written, which is all the two PDF checks look at
    expect(byId['docs-edit/pdf:docs-export.pdf'].status).toBe('PASS')

    // the address WebView2 gives the same viewer
    const windows = rowsOf(
      await docsRun({
        records: [
          ...DOCS_RECORDS.slice(0, 8),
          ok(8, 'query', { value: 'http://genoffice-app-pdf.localhost/index.html' }),
        ],
      }),
    )
    expect(windows[tab].status).toBe('PASS')
    expect(windows[status].evidence).toMatch(/= ""$/)
  })

  it('an app that exited with the deadline status', async () => {
    const rows = await docsRun({ exit: 124 })
    expect(rowsOf(rows)['docs-edit/run'].evidence).toMatch(
      /exit status 124 \(passed its deadline\)/,
    )
  })

  it('a scenario that was never run', async () => {
    const rows = await runChecks({
      root,
      scenarios: ['docs-edit'],
      io: realIo,
      repoRoot: root,
      checks: docsChecks,
    })
    expect(rows.every((row) => row.status === 'FAIL')).toBe(true)
    expect(rows[0].evidence).toMatch(/not run/)
  })

  it('a saved file without the marker, though the renderer showed it', async () => {
    layout('docs-edit', {
      steps: DOCS_STEPS,
      records: [
        ok(0, 'open'),
        ok(1, 'type'),
        ok(2, 'query', { value: 'SEU-E2E-docs' }),
        ok(3, 'query', { value: 'SEU-E2E-docs' }),
        ok(4, 'exportPdf'),
        ok(5, 'screenshot'),
        ...PDF_TAB,
      ],
      files: { 'docs.docx': await docx('something else') },
    })
    const rows = await runChecks({
      root,
      scenarios: ['docs-edit'],
      io: { ...realIo, engineText: engineFinds('SEU-E2E-docs') },
      repoRoot: root,
      checks: docsChecks.filter((check) => check.kind === 'disk'),
    })
    expect(rows[1].status).toBe('FAIL')
    expect(rows[1].evidence).toMatch(/lacks "SEU-E2E-docs" in an independent read/)
  })

  it('a repo parser that disagrees with the independent read', async () => {
    const rows = await docsRun({ engine: engineFinds('nothing') })
    expect(rowsOf(rows)['docs-edit/disk:docs.docx'].status).toBe('FAIL')
    expect(rowsOf(rows)['docs-edit/disk:docs.docx'].evidence).toMatch(/repo parser's text lacks it/)
  })

  it('a printed text wrapped over two lines is the text, a text with a blank in it is not', async () => {
    const wrapped = rowsOf(await docsRun({ engine: engineFinds('Title SEU-E2E-\ndocs\nmore') }))
    expect(wrapped['docs-edit/pdfText:docs-export.pdf'].status).toBe('PASS')
    expect(wrapped['docs-edit/pdfText:docs-export.pdf'].evidence).toMatch(
      /wrapped over a line break/,
    )
    const spaced = rowsOf(await docsRun({ engine: engineFinds('Title SEU-E2E- docs') }))
    expect(spaced['docs-edit/pdfText:docs-export.pdf'].status).toBe('FAIL')
  })

  it('a blank screenshot', async () => {
    await docsRun()
    fs.writeFileSync(path.join(root, 'docs-edit', 'out', 'docs-after.png'), png(320, 240, 1))
    const rows = await runChecks({
      root,
      scenarios: ['docs-edit'],
      io: { ...realIo, engineText: engineFinds('SEU-E2E-docs') },
      repoRoot: root,
      checks: docsChecks,
    })
    expect(rowsOf(rows)['docs-edit/screenshot:docs-after'].status).toBe('FAIL')
    expect(rowsOf(rows)['docs-edit/screenshot:docs-after'].evidence).toMatch(/blank/)
  })
})

describe('what is UNVERIFIED, not PASS', () => {
  it('a repo parser that could not run does not fail the file, and says so', async () => {
    const rows = await docsRun({ engine: engineGone })
    const byId = rowsOf(rows)
    expect(byId['docs-edit/disk:docs.docx'].status).toBe('PASS')
    expect(byId['docs-edit/disk:docs.docx'].evidence).toMatch(
      /repo parser did not run \(tsx is not installed\)/,
    )
    expect(byId['docs-edit/pdfText:docs-export.pdf'].status).toBe('UNVERIFIED')
    expect(exitCodeOf(rows)).toBe(0)
    expect(exitCodeOf(rows, true)).toBe(2)
  })
})

describe('the OCR job against the Electron code path', () => {
  const checks = CHECKS.filter(
    (check) => check.scenario === 'pdf-ocr' && check.kind === 'ocrBaseline',
  )
  const run = async (app, baseline) => {
    const dir = layout('pdf-ocr', {
      steps: [{ op: 'query', as: 'ocr-text', js: '1' }],
      records: [ok(0, 'query', { value: app })],
    })
    const file = path.join(dir, 'electron.json')
    if (baseline === undefined) fs.rmSync(file, { force: true })
    else fs.writeFileSync(file, JSON.stringify(baseline))
    const rows = await runChecks({
      root,
      scenarios: ['pdf-ocr'],
      io: realIo,
      repoRoot: root,
      checks,
    })
    return rowsOf(rows)['pdf-ocr/ocrBaseline:ocr-text']
  }
  const electron = { ms: 1000, statuses: ['ocr', 'ocr'], text: 'SEUOFFICE OCR CHECK\nThe fox.' }

  it('passes the same text, laid out otherwise, within 110% of the time', async () => {
    const row = await run({ text: 'SEUOFFICE OCR CHECK The fox.', ms: 1100 }, electron)
    expect(row.status).toBe('PASS')
    expect(row.evidence).toMatch(/app 1100 ms .* Electron path 1000 ms, bound 1100 ms/)
  })

  it('fails a slower job, other text, an unrecovered baseline page, or no baseline', async () => {
    expect((await run({ text: 'SEUOFFICE OCR CHECK The fox.', ms: 1101 }, electron)).status).toBe(
      'FAIL',
    )
    const other = await run({ text: 'SEUOFFICE OCR CHEK The fox.', ms: 500 }, electron)
    expect(other.evidence).toMatch(/page 1 text differs/)
    const scanned = await run(
      { text: 'SEUOFFICE OCR CHECK The fox.', ms: 500 },
      { ...electron, statuses: ['ocr', 'scanned'] },
    )
    expect(scanned.evidence).toMatch(/did not recover every page: ocr, scanned/)
    expect((await run({ text: 'x', ms: 1 }, undefined)).evidence).toMatch(/did not run/)
  })
})

describe('the macOS print panel', () => {
  const checks = CHECKS.filter((check) => check.kind === 'printPanel')
  const run = async (dialogs) => {
    const dir = layout('docs-print-mac', { steps: [], records: [] })
    if (dialogs) {
      fs.writeFileSync(
        path.join(dir, 'out', 'e2e-dialogs.jsonl'),
        dialogs.map((entry) => JSON.stringify(entry)).join('\n'),
      )
    }
    const rows = await runChecks({ root, scenarios: ['docs-print-mac'], io: realIo, checks })
    return rowsOf(rows)['docs-print-mac/printPanel']
  }
  const shown = { sheet: 'NSPrintPanelSheet', title: 'Print' }
  const cancelled = { dialog: 'print', shown, answer: 'cancel' }
  const button = { dialog: 'printClosed', via: 'cancelButton' }
  const unprinted = { dialog: 'printDone', printed: false }

  it('passes a panel that was attached and closed by its Cancel, the print unprinted', async () => {
    const row = await run([{ dialog: 'message' }, cancelled, button, unprinted])
    expect(row.status).toBe('PASS')
    expect(row.evidence).toMatch(/NSPrintPanelSheet "Print" shown, closed by its Cancel button/)
  })

  it('fails no panel, no sheet, an unfit answer, or no answer', async () => {
    expect((await run(undefined)).evidence).toMatch(/never reached/)
    expect((await run([{ dialog: 'message' }])).evidence).toMatch(/never reached the shell/)
    const none = await run([{ dialog: 'print', shown: { sheet: null }, answer: 'cancel' }])
    expect(none.evidence).toMatch(/no sheet/)
    const unfit = await run([{ dialog: 'print', shown, answer: 'save', error: 'does not fit' }])
    expect(unfit.evidence).toMatch(/did not fit/)
    const unanswered = await run([{ dialog: 'print', shown, answer: null, unanswered: true }])
    expect(unanswered.status).toBe('FAIL')
  })

  it('fails a forced close or a print that did not end cancelled', async () => {
    const forced = await run([cancelled, { dialog: 'printClosed', via: 'endSheet' }, unprinted])
    expect(forced.evidence).toMatch(/Cancel button did not close it: .*endSheet/)
    expect((await run([cancelled, unprinted])).evidence).toMatch(/no printClosed/)
    const printed = await run([cancelled, button, { dialog: 'printDone', printed: true }])
    expect(printed.evidence).toMatch(/did not end cancelled/)
    expect((await run([cancelled, button])).evidence).toMatch(/no printDone/)
  })
})

describe('exports that stay on the editor tab (mindmap, diagram)', () => {
  it('check the PDF file, its text, and export-status without requiring a PDF tab', () => {
    for (const scenario of ['mindmap-edit', 'diagram-edit']) {
      const checks = CHECKS.filter((check) => check.scenario === scenario)
      expect(checks.some((check) => check.kind === 'pdf')).toBe(true)
      expect(checks.some((check) => check.kind === 'pdfText')).toBe(true)
      expect(checks.some((check) => check.kind === 'query' && check.as === 'export-status')).toBe(
        true,
      )
      expect(checks.some((check) => check.kind === 'query' && check.as === 'export-tab')).toBe(
        false,
      )
    }
    for (const scenario of ['docs-edit', 'sheets-edit', 'slides-edit', 'hwp-edit', 'hwpx-edit']) {
      const checks = CHECKS.filter((check) => check.scenario === scenario)
      expect(checks.some((check) => check.kind === 'query' && check.as === 'export-tab')).toBe(true)
    }
  })
})

describe('sheets-big goto assertion and hwpx-pages multi-page regression', () => {
  it('fails when sheets-big prep-goto-settled stays false', async () => {
    const { steps } = JSON.parse(
      fs.readFileSync(new URL('../e2e/scenarios/sheets-big.json', import.meta.url), 'utf8'),
    )
    const records = steps.map((step, i) => {
      if (step.as === 'prep-goto-settled') return ok(i, 'query', { value: false })
      if (step.as === 'big-before' || step.as === 'big-after')
        return ok(i, 'query', { value: { status: 'ok', result: { values: [['SEU-E2E-big']] } } })
      return ok(i, step.op, { ms: 100 })
    })
    layout('sheets-big', { steps, records })
    const rows = await runChecks({
      root,
      scenarios: ['sheets-big'],
      io: {
        ...realIo,
        engineText: engineFinds('SEU-E2E-big'),
        independentText: async () => 'SEU-E2E-big',
      },
      coedit: false,
    })
    const settled = rows.find((row) => row.id === 'sheets-big/query:prep-goto-settled')
    expect(settled?.status).toBe('FAIL')
  })

  it('keeps multi-page hwpx (page-number-pages.hwpx) regression checks with page breaks and page numbers', async () => {
    const checks = CHECKS.filter((check) => check.scenario === 'hwpx-pages')
    const pdf = checks.find((check) => check.kind === 'pdf')
    const pdfText = checks.find((check) => check.kind === 'pdfText')
    expect(pdf?.minPages).toBeGreaterThanOrEqual(6)
    expect(Array.isArray(pdfText?.contains)).toBe(true)
    expect(pdfText?.contains).toEqual(
      expect.arrayContaining([
        'SEUE2Ehwpxpages',
        'Preface',
        '- 2 -',
        '- 4 -',
        'Chapter one',
        '- 1 -',
      ]),
    )
    // Missing one of the required page-number strings must FAIL pdfText.
    const steps = [{ op: 'exportPdf', path: 'hwpx-pages-export.pdf' }]
    layout('hwpx-pages', {
      steps,
      records: [ok(0, 'exportPdf')],
      files: { 'hwpx-pages-export.pdf': Buffer.from('%PDF-1.4') },
    })
    const rows = await runChecks({
      root,
      scenarios: ['hwpx-pages'],
      checks: [pdfText],
      io: { ...realIo, engineText: engineFinds('SEUE2Ehwpxpages Cover Preface') },
      coedit: false,
    })
    expect(rows.find((row) => row.id === 'hwpx-pages/pdfText:hwpx-pages-export.pdf')?.status).toBe(
      'FAIL',
    )
  })

  it('uses OCR fallback for docs-print-win outlined-glyph PDFs without weakening exports', async () => {
    layout('docs-print-win', {
      steps: [
        { op: 'query', as: 'print-preview', js: '1' },
        { op: 'wait', ms: 1 },
      ],
      records: [ok(0, 'query', { value: { ready: true } }), ok(1, 'wait')],
      files: { 'docs-printed.pdf': Buffer.from('%PDF-1.4') },
    })
    const emptyEngine = async () => ({ ok: true, text: '' })

    const ocrPass = await runChecks({
      root,
      scenarios: ['docs-print-win'],
      io: {
        ...realIo,
        pdfPageCount: async () => 2,
        engineText: emptyEngine,
        ocrPdfText: async () => ({ ok: true, text: 'SEU - E2E - print 标题\n第一段。' }),
      },
      coedit: false,
    })
    const passRow = ocrPass.find((row) => row.id === 'docs-print-win/pdfText:docs-printed.pdf')
    expect(passRow?.status).toBe('PASS')
    expect(passRow?.evidence).toContain('OCR')

    const ocrFail = await runChecks({
      root,
      scenarios: ['docs-print-win'],
      io: {
        ...realIo,
        pdfPageCount: async () => 2,
        engineText: emptyEngine,
        ocrPdfText: async () => ({ ok: true, text: 'unrelated page content' }),
      },
      coedit: false,
    })
    expect(
      ocrFail.find((row) => row.id === 'docs-print-win/pdfText:docs-printed.pdf')?.status,
    ).toBe('FAIL')

    // Regular PDF exports still require an embedded text layer (must not call ocrPdfText).
    let exportOcrCalled = false
    layout('docs-edit', {
      steps: [
        { op: 'query', as: 'docs-before', js: '1' },
        { op: 'query', as: 'docs-after', js: '1' },
        { op: 'query', as: 'export-status', js: '1' },
        { op: 'query', as: 'export-tab', js: '1' },
      ],
      records: [
        ok(0, 'query', { value: 'SEU-E2E-docs' }),
        ok(1, 'query', { value: 'SEU-E2E-docs' }),
        ok(2, 'query', { value: '' }),
        ok(3, 'query', { value: 'genoffice-app-pdf://localhost/index.html' }),
      ],
      files: { 'docs-export.pdf': Buffer.from('%PDF-1.4') },
    })
    const exportRows = await runChecks({
      root,
      scenarios: ['docs-edit'],
      io: {
        ...realIo,
        pdfPageCount: async () => 1,
        engineText: emptyEngine,
        ocrPdfText: async () => {
          exportOcrCalled = true
          return { ok: true, text: 'SEU-E2E-docs' }
        },
      },
      coedit: false,
    })
    expect(exportOcrCalled).toBe(false)
    expect(exportRows.find((row) => row.id === 'docs-edit/pdfText:docs-export.pdf')?.status).toBe(
      'UNVERIFIED',
    )
  })
})

describe('numbers and values inside a query', () => {
  const steps = [
    { op: 'waitReady', timeoutMs: 1 },
    { op: 'query', as: 'pdf-pages', js: '1' },
    { op: 'query', as: 'pdf-current', js: '1' },
    { op: 'waitReady', timeoutMs: 1 },
  ]
  const checks = [
    ...CHECKS.filter(
      (check) => check.scenario === 'pdf-view' && ['pdf-pages', 'pdf-current'].includes(check.as),
    ),
    {
      scenario: 'pdf-view',
      kind: 'stepMs',
      op: 'waitReady',
      nth: 1,
      max: 1000,
      title: 'first ready in time',
    },
    {
      scenario: 'pdf-view',
      kind: 'stepMs',
      op: 'waitReady',
      nth: 2,
      max: 1000,
      title: 'second ready in time',
    },
  ]
  it('compares a nested value exactly, and bounds the time of a step', async () => {
    layout('pdf-view', {
      steps,
      records: [
        ok(0, 'waitReady', { ms: 999 }),
        ok(1, 'query', { value: { status: 'error', error: { detail: { valid_range: '1-5' } } } }),
        ok(2, 'query', { value: { status: 'ok', result: { page: 2 } } }),
        ok(3, 'waitReady', { ms: 1001 }),
      ],
    })
    const rows = await runChecks({
      root,
      scenarios: ['pdf-view'],
      io: realIo,
      repoRoot: root,
      checks,
    })
    const byId = rowsOf(rows)
    expect(byId['pdf-view/query:pdf-pages'].status).toBe('PASS')
    expect(byId['pdf-view/query:pdf-current'].status).toBe('FAIL')
    expect(byId['pdf-view/query:pdf-current'].evidence).toMatch(/= 2, wanted 3/)
    expect(byId['pdf-view/stepMs:waitReady1'].status).toBe('PASS')
    expect(byId['pdf-view/stepMs:waitReady2'].status).toBe('FAIL')
    expect(byId['pdf-view/stepMs:waitReady2'].evidence).toMatch(/took 1001 ms, bound 1000 ms/)
  })
})

describe('co-editing', () => {
  const write = (file, text) => {
    fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true })
    fs.writeFileSync(path.join(root, file), text)
  }
  const webOnly = () => {
    write('packages/web-platform/src/collab-page.ts', 'window.seuCollab = {}')
    write('apps/shell/src/main/index.ts', 'export {}')
    write('apps/web/tests/collab-docs.spec.ts', '')
    write('packages/collab/tests/server.test.ts', '')
  }

  it('passes for a web-bundle feature when the web job passed on the commit', () => {
    webOnly()
    const result = coeditCheck(root, { sha: 'abc', run: 7, conclusion: 'success' })
    expect(result.status).toBe('PASS')
    expect(result.evidence).toMatch(/web-bundle feature.*seuoffice run 7 passed on abc/)
    expect(result.evidence).toMatch(/apps\/web\/tests\/collab-\*\.spec\.ts \(1 files\)/)
  })

  it('FAILs when the web job did not run on the commit, or did not pass', () => {
    webOnly()
    expect(coeditCheck(root, null).status).toBe('FAIL')
    expect(coeditCheck(root, null).evidence).toMatch(/run it on the same commit first/)
    const failed = coeditCheck(root, { sha: 'abc', run: 7, conclusion: 'failure' })
    expect(failed.status).toBe('FAIL')
    expect(failed.evidence).toMatch(/ended failure/)
  })

  it('FAILs when a desktop source reaches the session, whatever the web job did', () => {
    write('apps/docs/src/preload/index.ts', "import '@seuoffice/collab/client'")
    write('packages/web-platform/src/collab-page.ts', 'window.seuCollab = {}')
    expect(coeditCheck(root, { sha: 'abc', run: 7, conclusion: 'success' }).status).toBe('FAIL')
  })

  it('holds for this repository', () => {
    const result = coeditCheck(path.resolve(import.meta.dirname, '../../..'), {
      sha: 'abc',
      run: 7,
      conclusion: 'success',
    })
    expect(result.evidence).not.toMatch(/reference co-editing/)
    expect(result.status).toBe('PASS')
  })
})

describe('readers of the saved files', () => {
  const write = (name, content) => {
    const file = path.join(root, name)
    fs.writeFileSync(file, content)
    return file
  }

  it('joins a marker split over runs of one paragraph, but not across paragraphs', () => {
    expect(
      xmlText('<w:p><w:t>SEU-E2E</w:t><w:t>-docs</w:t></w:p><w:p><w:t>x&amp;y</w:t></w:p>'),
    ).toBe('SEU-E2E-docs\nx&y\n')
  })

  it('reads a docx, an xlsx (shared and inline strings) and a pptx', async () => {
    expect(await independentText(write('a.docx', await docx('SEU-E2E-docs')))).toContain(
      'SEU-E2E-docs',
    )
    const xlsx = new JSZip()
    xlsx.file('xl/sharedStrings.xml', '<sst><si><t>한글</t></si></sst>')
    xlsx.file(
      'xl/worksheets/sheet1.xml',
      '<worksheet><sheetData><row><c t="inlineStr"><is><t>SEU-E2E-sheets</t></is></c></row></sheetData></worksheet>',
    )
    const text = await independentText(
      write('b.xlsx', await xlsx.generateAsync({ type: 'nodebuffer' })),
    )
    expect(text).toContain('한글')
    expect(text).toContain('SEU-E2E-sheets')
    const pptx = new JSZip()
    pptx.file(
      'ppt/slides/slide1.xml',
      '<p:sld><a:p><a:r><a:t>SEU-E2E-slides</a:t></a:r></a:p></p:sld>',
    )
    expect(
      await independentText(write('c.pptx', await pptx.generateAsync({ type: 'nodebuffer' }))),
    ).toContain('SEU-E2E-slides')
  })

  it('reads a compressed and a plain HWP body, and an HWPX section', async () => {
    const hwp = (compressed, text) => {
      const header = Buffer.alloc(256)
      header.writeUInt32LE(compressed ? 1 : 0, 36)
      const body = Buffer.from(`\u0000\u0000${text}\r`, 'utf16le')
      const cfb = CFB.utils.cfb_new()
      CFB.utils.cfb_add(cfb, '/FileHeader', header)
      CFB.utils.cfb_add(cfb, '/BodyText/Section0', compressed ? deflateRawSync(body) : body)
      return Buffer.from(CFB.write(cfb, { type: 'buffer' }))
    }
    expect(hwpBinaryText(hwp(true, 'SEU-E2E-hwp 한글'))).toContain('SEU-E2E-hwp 한글')
    expect(hwpBinaryText(hwp(false, 'plain'))).toContain('plain')
    expect(await independentText(write('d.hwp', hwp(true, 'SEU-E2E-hwp')))).toContain('SEU-E2E-hwp')
    const hwpx = new JSZip()
    hwpx.file(
      'Contents/section0.xml',
      '<hs:sec><hp:p><hp:run><hp:t>SEU-E2E-hwpx</hp:t></hp:run></hp:p></hs:sec>',
    )
    expect(
      await independentText(write('e.hwpx', await hwpx.generateAsync({ type: 'nodebuffer' }))),
    ).toContain('SEU-E2E-hwpx')
  })

  it('opens a compressed draw.io diagram', () => {
    const xml = '<mxGraphModel><root><mxCell value="SEU-E2E-diagram"/></root></mxGraphModel>'
    const packed = deflateRawSync(Buffer.from(encodeURIComponent(xml))).toString('base64')
    expect(drawioText(`<mxfile><diagram id="1">${packed}</diagram></mxfile>`)).toContain(
      'SEU-E2E-diagram',
    )
  })

  it('reads a mind map, Markdown and HTML', async () => {
    expect(await independentText(write('f.xmind', await mindMap()))).toContain('Branch one')
    expect(await independentText(write('g.md', '# SEU-E2E-markdown'))).toContain('SEU-E2E-markdown')
    expect(await independentText(write('h.html', '<p>SEU-E2E-html</p>'))).toContain('SEU-E2E-html')
  })

  it('refuses what it cannot read instead of guessing', async () => {
    await expect(independentText(write('i.docx', 'not a zip'))).rejects.toThrow()
    await expect(independentText(write('j.bin', 'x'))).rejects.toThrow(/no independent reader/)
  })
})

describe('the fixtures the scenarios open', () => {
  it('builds the big workbook with the cells the far-cell scenario edits', async () => {
    const template = path.resolve(
      import.meta.dirname,
      '../../../apps/shell/build/shell-new/blank.xlsx',
    )
    const book = await JSZip.loadAsync(await bigWorkbook(template, 120, 10))
    const sheet = await book.file('xl/worksheets/sheet1.xml').async('string')
    expect(sheet).toContain('<dimension ref="A1:J121"/>')
    expect(sheet).toContain('<c r="J121"><v>1089</v></c>')
  })

  it('builds a five-page PDF', async () => {
    const file = path.join(root, 'multipage.pdf')
    fs.writeFileSync(file, await multiPagePdf())
    const { pdfPageCount } = await import('./e2e-disk.mjs')
    expect(await pdfPageCount(file)).toBe(5)
  })

  it('fills the placeholders of a scenario with forward-slash paths', () => {
    const scenario = {
      steps: [
        { op: 'open', path: '${WORK}/a.docx' },
        { op: 'open', path: '${FIXTURES}/b.pdf' },
        { op: 'wait', ms: 5 },
      ],
    }
    expect(
      render(scenario, { WORK: 'C:/w', FIXTURES: 'C:/f' }).steps.map((step) => step.path),
    ).toEqual(['C:/w/a.docx', 'C:/f/b.pdf', undefined])
  })

  it.each(['hwp-edit', 'hwpx-edit', 'hwpx-pages'])(
    '%s waits for the opened document and its caret',
    (name) => {
      const { steps } = JSON.parse(
        fs.readFileSync(new URL(`../e2e/scenarios/${name}.json`, import.meta.url), 'utf8'),
      )
      const prep = new Function('document', `return ${steps.find((s) => s.as === 'prep-caret').js}`)
      let handler = null
      let command
      const input = { tagName: 'TEXTAREA', focus: () => (frame.document.activeElement = input) }
      const frame = {
        focus() {},
        document: { activeElement: null, querySelector: () => input },
        rhwpStudio: {
          automation: {
            registerCommand: (def) => (command = def),
            execute(_id, params) {
              try {
                command.execute({ getInputHandler: () => handler }, params)
                return { ok: true }
              } catch {
                return { ok: false }
              }
            },
          },
        },
      }
      const host = { dataset: { phase: 'loading' } }
      const document = {
        querySelector: (selector) => (selector === '.hwp-app' ? host : { contentWindow: frame }),
      }
      expect(prep(document)).toBe(false)
      host.dataset.phase = 'ready'
      expect(prep(document)).toBe(false)
      handler = { moveCursorTo: () => false }
      expect(prep(document)).toBe(false)
      handler.moveCursorTo = () => {
        input.focus()
        return true
      }
      expect(prep(document)).toBe(true)
    },
  )

  it('names, in every scenario file, only checks the checker knows', () => {
    const dir = path.resolve(import.meta.dirname, '../e2e/scenarios')
    const names = fs.readdirSync(dir).map((file) => file.replace(/\.json$/, ''))
    for (const check of CHECKS.filter((candidate) => candidate.scenario !== '*')) {
      expect(names, `${check.scenario} has no scenario file`).toContain(check.scenario)
      if (check.kind === 'query') {
        const steps = JSON.parse(
          fs.readFileSync(path.join(dir, `${check.scenario}.json`), 'utf8'),
        ).steps
        expect(
          steps.some((step) => step.op === 'query' && step.as === check.as),
          `${check.scenario} has no query ${check.as}`,
        ).toBe(true)
      }
    }
    for (const name of names) {
      expect(
        CHECKS.some((check) => check.scenario === name),
        `${name} has no checks`,
      ).toBe(true)
    }
  })
})

describe('the report', () => {
  it('prints one line per check and a count', async () => {
    const rows = await docsRun()
    expect(formatRow(rows[0])).toMatch(/^PASS\s+docs-edit\/run\s+every step ran/)
    expect(summary(rows)).toBe(`${rows.length} PASS, 0 FAIL, 0 UNVERIFIED of ${rows.length} checks`)
    expect(markdown(rows).split('\n')[0]).toBe(summary(rows))
  })

  it('reads a log with a broken line as a failure of the run, not a crash', () => {
    layout('docs-edit', { steps: DOCS_STEPS, records: null })
    fs.writeFileSync(
      path.join(root, 'docs-edit', 'out', 'e2e.jsonl'),
      '{"step":0,"op":"open","ok":true,"ms":1}\n{broken\n',
    )
    const run = loadRun(root, 'docs-edit', realIo)
    expect(run.records).toHaveLength(1)
    expect(run.unreadable).toBe(1)
    expect(parseJsonl('').records).toEqual([])
  })
})

describe('the staging of resources', () => {
  it('keeps what was built, falls back to the host target, and lists the rest', async () => {
    const { splitResources } = await import('../e2e/stage-resources.mjs')
    const built = new Set(['docs/out', 'sidecar/target/release/xlsx-sidecar.exe'])
    const exists = (file) =>
      [...built].some((suffix) => file.split(path.sep).join('/').endsWith(suffix))
    const { kept, skipped } = splitResources(
      {
        'docs/out': 'modules/docs',
        'sidecar/target/x86_64-pc-windows-gnu/release/xlsx-sidecar.exe': 'native/xlsx-sidecar.exe',
        'cli/dist/seuoffice.cjs': 'cli/seuoffice.cjs',
      },
      exists,
    )
    expect(Object.keys(kept)).toEqual([
      'docs/out',
      'sidecar/target/x86_64-pc-windows-gnu/release/xlsx-sidecar.exe',
    ])
    expect(
      kept['sidecar/target/x86_64-pc-windows-gnu/release/xlsx-sidecar.exe'].found
        .split(path.sep)
        .join('/'),
    ).toMatch(/sidecar\/target\/release\/xlsx-sidecar\.exe$/)
    expect(skipped).toEqual(['cli/dist/seuoffice.cjs'])
  })
})
