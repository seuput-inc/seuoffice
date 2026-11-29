#!/usr/bin/env node
// Decides the real-app tests (gate=e2e). The app ran each scenario (`SeuOffice --e2e <scenario>
// --out <dir>`) and wrote what it saw to <dir>/e2e.jsonl; it decided nothing. This reads those
// records, the files the app saved and exported, and prints one line per check:
//
//   PASS        the evidence line shows what the check asks for
//   FAIL        it shows the opposite, or a step the scenario asks for never ran
//   UNVERIFIED  nothing here bears on it (a reader that does not exist, a tool that did not run)
//
// Layout, per scenario <name> under <root> (the workflow makes it):
//
//   <root>/<name>/scenario.json   the scenario as run, placeholders replaced
//   <root>/<name>/out/e2e.jsonl   one JSON object per step: step, op, ok, ms, value?, error?
//   <root>/<name>/out/*.png       screenshots
//   <root>/<name>/work/           the files the scenario opened, saved and exported
//   <root>/<name>/exit-code.txt   the app's exit status
//
// Exit status: 1 when anything FAILs (a missing step included), 0 otherwise; 2 when only
// UNVERIFIED lines are left and --strict is given.
//
//   node e2e-check.mjs --root <dir> [--scenarios <dir>] [--only a,b] [--os macOS|Windows]
//                      [--json out.json] [--markdown out.md] [--web-job web.json] [--strict]
//
// --web-job names a JSON file `{ sha, run, conclusion }`: the web job of the seuoffice
// workflow on this commit, which the co-editing check asks for (null JSON: none ran).

import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { decodePng } from './probe-media.mjs'
import { REPO_ROOT, engineText, independentText, ocrPdfText, pdfPageCount } from './e2e-disk.mjs'

// ------------------------------------------------------------------------------------ the checks

const nfc = (text) => text.normalize('NFC')
const MAX_OPEN_MS = 90000

/** What each scenario must show. The scenario files say what to do; this says what counts. */
const query = (scenario, as, title, expect) => ({ scenario, kind: 'query', as, title, ...expect })
const disk = (scenario, file, title, contains, extra) => ({
  scenario,
  kind: 'disk',
  file,
  title,
  contains,
  ...extra,
})
/**
 * An export writes the PDF and, for editors whose main process calls `openGeneratedPath`, opens it
 * in a tab of its own. `opensTab: false` covers mindmap and diagram, which write the PDF in place
 * without opening a PDF tab in either the Electron or the Tauri shell.
 */
const exported = (scenario, file, title, contains, { opensTab = true, minPages = 1 } = {}) => [
  {
    scenario,
    kind: 'pdf',
    file,
    title: `${title}: a PDF of at least ${minPages === 1 ? 'one page' : `${minPages} pages`}`,
    minPages,
  },
  { scenario, kind: 'pdfText', file, title: `${title}: the PDF carries the text`, contains },
  query(scenario, 'export-status', `${title}: no page reports a failed export`, { equals: '' }),
  ...(opensTab
    ? [
        query(scenario, 'export-tab', `${title}: the PDF opens in a tab of its own`, {
          contains: 'genoffice-app-pdf',
        }),
      ]
    : []),
]
const screenshot = (scenario, name, title) => ({ scenario, kind: 'screenshot', name, title })
const reopen = (scenario, as, contains, title = 'the editor shows the text after reopen') =>
  query(scenario, as, title, { contains })
const typed = (scenario, as, contains) =>
  query(scenario, as, 'the editor shows the typed text before saving', { contains })

export const CHECKS = [
  typed('docs-edit', 'docs-before', 'SEU-E2E-docs'),
  reopen('docs-edit', 'docs-after', 'SEU-E2E-docs'),
  disk('docs-edit', 'docs.docx', 'the saved .docx holds the text', 'SEU-E2E-docs'),
  ...exported('docs-edit', 'docs-export.pdf', 'docs export', 'SEU-E2E-docs'),
  screenshot('docs-edit', 'docs-after', 'the window shows the document'),

  reopen(
    'docs-new',
    'docs-new-after',
    'SEU-E2E-docs-new',
    'a new document, saved to a chosen path, reopens with the text',
  ),
  disk(
    'docs-new',
    'docs-new.docx',
    'the new document was written to the chosen path',
    'SEU-E2E-docs-new',
  ),

  query('docs-ime', 'ime-before', 'Korean 2-Set keys gksrmf compose 한글 in the editor', {
    contains: '한글',
  }),
  reopen('docs-ime', 'ime-after', '한글', 'the composed 한글 is there after save and reopen'),
  disk('docs-ime', 'docs-ime.docx', 'the saved .docx holds 한글', '한글'),

  query('docs-paste', 'paste-text', 'pasted clipboard text lands in the document', {
    contains: 'SEU-E2E-PASTE-TEXT',
  }),
  query('docs-paste', 'paste-html', 'pasted clipboard HTML keeps its bold', {
    path: 'bold',
    contains: 'SEU-E2E-PASTE-HTML',
  }),
  query('docs-paste', 'paste-roundtrip', 'select all, copy and paste back keeps the pasted text', {
    contains: 'SEU-E2E-PASTE-HTML',
  }),

  disk(
    'docs-quit',
    'docs-quit.docx',
    'quitting with a dirty document and answering save writes it',
    'SEU-E2E-quit',
  ),
  ...[
    ['sheets', 'sheets-quit.xlsx'],
    ['slides', 'slides-quit.pptx'],
    ['hwp', 'hwp-quit.hwp'],
    ['markdown', 'markdown-quit.md'],
    ['html', 'html-quit.html'],
  ].map(([kind, file]) =>
    disk(
      `${kind}-quit`,
      file,
      `quitting with a dirty ${kind} document and answering save writes it`,
      `SEU-E2E-quit-${kind}`,
    ),
  ),

  // Print (gate doc, G3). macOS: the print command reaches the system print panel, which the
  // run closes with its Cancel button; the document stays as it was and takes input, and the
  // print path's PDF (the page's own Save As) carries the text. Windows: the real system dialog
  // prints to "Microsoft Print to PDF", driven from outside the app (e2e/print-to-pdf.ps1).
  query('docs-print-mac', 'print-preview', 'the print command opens the print preview', {
    path: 'ready',
    equals: true,
  }),
  {
    scenario: 'docs-print-mac',
    kind: 'printPanel',
    title: 'printing shows the system print panel, and its Cancel closes it',
  },
  query('docs-print-mac', 'print-after-cancel', 'a cancelled print leaves the document unchanged', {
    path: 'same',
    equals: true,
  }),
  query('docs-print-mac', 'print-usable', 'the document takes input after the cancelled print', {
    path: 'text',
    contains: 'SEU-E2E-print-after',
  }),
  {
    scenario: 'docs-print-mac',
    kind: 'pdf',
    file: 'docs-print.pdf',
    title: 'the print path writes a PDF of at least one page',
    minPages: 1,
  },
  {
    scenario: 'docs-print-mac',
    kind: 'pdfText',
    file: 'docs-print.pdf',
    title: "the print path's PDF carries the text",
    contains: 'SEU-E2E-print-after',
  },
  query('docs-print-win', 'print-preview', 'the print preview offers the system dialog', {
    path: 'ready',
    equals: true,
  }),
  {
    scenario: 'docs-print-win',
    kind: 'pdf',
    file: 'docs-printed.pdf',
    title: 'the system dialog prints to Microsoft Print to PDF: a PDF of at least one page',
    minPages: 1,
  },
  {
    scenario: 'docs-print-win',
    kind: 'pdfText',
    file: 'docs-printed.pdf',
    title: 'the printed PDF carries the text',
    contains: 'SEU-E2E-print',
    ocrFallback: true,
  },

  typed('sheets-edit', 'sheets-before', 'SEU-E2E-sheets'),
  reopen('sheets-edit', 'sheets-after', 'SEU-E2E-sheets'),
  disk('sheets-edit', 'sheets.xlsx', 'the saved .xlsx holds the text', 'SEU-E2E-sheets'),
  ...exported('sheets-edit', 'sheets-export.pdf', 'sheets export', 'SEU-E2E-sheets'),
  screenshot('sheets-edit', 'sheets-after', 'the window shows the workbook'),

  query('sheets-ime', 'ime-before', 'Korean 2-Set keys gksrmf compose 한글 in a cell', {
    contains: '한글',
  }),
  reopen(
    'sheets-ime',
    'ime-after',
    '한글',
    'the composed 한글 is in the cell after save and reopen',
  ),
  disk('sheets-ime', 'sheets-ime.xlsx', 'the saved .xlsx holds 한글', '한글'),

  query('sheets-paste', 'paste-cell', 'pasted clipboard text lands in the cell', {
    contains: 'SEU-E2E-PASTE-CELL',
  }),
  query('sheets-paste', 'paste-block', 'a pasted tab-separated block fills C1:D2', {
    contains: 'SEU-E2E-D2',
  }),
  reopen('sheets-paste', 'paste-after', 'SEU-E2E-D2', 'D2 holds the pasted value after reopen'),
  disk(
    'sheets-paste',
    'sheets-paste.xlsx',
    'the saved .xlsx holds the pasted cell',
    'SEU-E2E-PASTE-CELL',
  ),

  query('sheets-big', 'prep-goto-settled', 'the 50000-row workbook selection reaches J50000', {
    equals: true,
  }),
  typed('sheets-big', 'big-before', 'SEU-E2E-big'),
  reopen(
    'sheets-big',
    'big-after',
    'SEU-E2E-big',
    'the far cell holds the text after save and reopen',
  ),
  disk(
    'sheets-big',
    'big.xlsx',
    'the saved 50000-row .xlsx holds the far cell text',
    'SEU-E2E-big',
    { engine: false },
  ),
  {
    scenario: 'sheets-big',
    kind: 'stepMs',
    op: 'waitReady',
    nth: 1,
    max: MAX_OPEN_MS,
    title: `the 50000-row workbook is ready within ${MAX_OPEN_MS / 1000} s`,
  },
  {
    scenario: 'sheets-big',
    kind: 'stepMs',
    op: 'waitReady',
    nth: 2,
    max: MAX_OPEN_MS,
    title: `it is ready again within ${MAX_OPEN_MS / 1000} s after save and reopen`,
  },

  reopen(
    'slides-edit',
    'slides-after',
    'SEU-E2E-slides',
    'the title shape text editor shows the text after reopen',
  ),
  disk('slides-edit', 'slides.pptx', 'the saved .pptx holds the text', 'SEU-E2E-slides'),
  ...exported('slides-edit', 'slides-export.pdf', 'slides export', 'SEU-E2E-slides'),
  screenshot('slides-edit', 'slides-after', 'the window shows the deck'),

  query('slides-ime', 'ime-before', 'Korean 2-Set keys gksrmf compose 한글 in the title shape', {
    contains: '한글',
  }),
  reopen(
    'slides-ime',
    'ime-after',
    '한글',
    'the composed 한글 is in the shape after save and reopen',
  ),
  disk('slides-ime', 'slides-ime.pptx', 'the saved .pptx holds 한글', '한글'),

  query('hwp-edit', 'prep-caret', 'the opened HWP document accepts caret placement', {
    equals: true,
  }),
  query('hwp-edit', 'hwp-before', 'the HWP editor finds the typed text', { path: 'count', min: 1 }),
  query('hwp-edit', 'hwp-after', 'the HWP editor finds the text after reopen', {
    path: 'count',
    min: 1,
  }),
  disk('hwp-edit', 'hwp.hwp', 'the saved .hwp body holds the text', 'SEU-E2E-hwp'),
  ...exported('hwp-edit', 'hwp-export.pdf', 'hwp export', 'SEU-E2E-hwp'),
  screenshot('hwp-edit', 'hwp-after', 'the window shows the HWP document'),

  query('hwp-ime', 'prep-caret', 'the opened HWP document accepts caret placement', {
    equals: true,
  }),
  query('hwp-ime', 'ime-before', 'Korean 2-Set keys gksrmf compose 한글 in the HWP document', {
    path: 'count',
    min: 1,
  }),
  query('hwp-ime', 'ime-after', 'the HWP editor finds 한글 after save and reopen', {
    path: 'count',
    min: 1,
  }),
  disk('hwp-ime', 'hwp-ime.hwp', 'the saved .hwp body holds 한글', '한글'),

  query('hwpx-edit', 'prep-caret', 'the opened HWPX document accepts caret placement', {
    equals: true,
  }),
  query('hwpx-edit', 'hwp-before', 'the HWP editor finds the typed text', {
    path: 'count',
    min: 1,
  }),
  query('hwpx-edit', 'hwp-after', 'the HWP editor finds the text after reopen', {
    path: 'count',
    min: 1,
  }),
  disk('hwpx-edit', 'hwpx.hwpx', 'the saved .hwpx section holds the text', 'SEU-E2E-hwpx'),
  ...exported('hwpx-edit', 'hwpx-export.pdf', 'hwpx export', 'SEU-E2E-hwpx'),

  query('hwpx-pages', 'prep-caret', 'the multi-page HWPX document accepts caret placement', {
    equals: true,
  }),
  query('hwpx-pages', 'hwp-before', 'the HWP editor finds the typed text in the multi-page HWPX', {
    path: 'count',
    min: 1,
  }),
  query(
    'hwpx-pages',
    'hwp-after',
    'the HWP editor finds the text after reopen of the multi-page HWPX',
    {
      path: 'count',
      min: 1,
    },
  ),
  disk(
    'hwpx-pages',
    'hwpx-pages.hwpx',
    'the saved multi-page .hwpx section holds the text',
    'SEUE2Ehwpxpages',
  ),
  ...exported(
    'hwpx-pages',
    'hwpx-pages-export.pdf',
    'hwpx page-number export',
    ['SEUE2Ehwpxpages', 'Preface', '- 2 -', '- 4 -', 'Chapter one', '- 1 -'],
    { minPages: 6 },
  ),

  typed('markdown-edit', 'markdown-before', 'SEU-E2E-markdown'),
  reopen('markdown-edit', 'markdown-after', 'SEU-E2E-markdown'),
  disk('markdown-edit', 'markdown.md', 'the saved .md holds the text', 'SEU-E2E-markdown'),
  ...exported('markdown-edit', 'markdown-export.pdf', 'markdown export', 'SEU-E2E-markdown'),
  screenshot('markdown-edit', 'markdown-after', 'the window shows the note'),

  typed('html-edit', 'html-before', 'SEU-E2E-html'),
  reopen('html-edit', 'html-after', 'SEU-E2E-html'),
  disk('html-edit', 'html.html', 'the saved .html holds the text', 'SEU-E2E-html'),
  ...exported('html-edit', 'html-export.pdf', 'html export', 'SEU-E2E-html'),
  screenshot('html-edit', 'html-after', 'the window shows the page'),

  typed('mindmap-edit', 'mindmap-before', 'SEU-E2E-mindmap'),
  reopen('mindmap-edit', 'mindmap-after', 'SEU-E2E-mindmap'),
  disk('mindmap-edit', 'mindmap.xmind', 'the saved .xmind holds the topic', 'SEU-E2E-mindmap'),
  ...exported('mindmap-edit', 'mindmap-export.pdf', 'mindmap export', 'SEU-E2E-mindmap', {
    opensTab: false,
  }),

  // the draw.io editor is a cross-origin frame: the page asks it for its XML by draw.io's
  // own embed export message, which the diagram app uses too
  reopen(
    'diagram-edit',
    'diagram-after',
    'SEU-E2E-diagram',
    'the diagram editor holds the label after reopen',
  ),
  disk('diagram-edit', 'diagram.drawio', 'the saved .drawio holds the label', 'SEU-E2E-diagram'),
  ...exported('diagram-edit', 'diagram-export.pdf', 'diagram export', 'SEU-E2E-diagram', {
    opensTab: false,
  }),
  screenshot('diagram-edit', 'diagram-after', 'the window shows the diagram'),

  typed('epub-edit', 'epub-before', 'SEU-E2E-epub'),
  reopen('epub-edit', 'epub-after', 'SEU-E2E-epub'),
  disk('epub-edit', 'epub.epub', 'the saved .epub chapter holds the text', 'SEU-E2E-epub'),
  screenshot('epub-edit', 'epub-after', 'the window shows the book'),

  query('pdf-view', 'pdf-pages', 'the PDF viewer reports 5 pages', {
    path: 'error.detail.valid_range',
    equals: '1-5',
  }),
  query('pdf-view', 'pdf-goto', 'navigating to page 3 succeeds', { path: 'status', equals: 'ok' }),
  query('pdf-view', 'pdf-current', 'the viewer is on page 3 after navigating', {
    path: 'result.page',
    equals: 3,
  }),
  screenshot('pdf-view', 'pdf-page3', 'the window shows page 3'),

  // The PDF structure job recognises a scanned PDF with the native OCR helper; the Electron
  // app's code path runs on the same PDF and helper in the same job (e2e/ocr-baseline.mts)
  query('pdf-ocr', 'ocr-text', 'the structure job shows the text OCR recovered from page 1', {
    path: 'text',
    contains: 'SEUOFFICE OCR CHECK',
  }),
  {
    scenario: 'pdf-ocr',
    kind: 'ocrBaseline',
    as: 'ocr-text',
    file: 'electron.json',
    ratio: 1.1,
    title:
      "the structure job recovers the same page 1 text as the Electron app's code path, within 110% of its time",
  },
  screenshot('pdf-ocr', 'pdf-ocr', 'the window shows the page and its recovered text'),

  {
    scenario: '*',
    kind: 'coedit',
    title: 'co-editing is a web-bundle feature, tested on this commit',
  },
]

// ---------------------------------------------------------------------------------------- io

export const realIo = {
  exists: (file) => fs.existsSync(file),
  readText: (file) => fs.readFileSync(file, 'utf8'),
  readBytes: (file) => fs.readFileSync(file),
  size: (file) => fs.statSync(file).size,
  list: (dir) => fs.readdirSync(dir),
  independentText,
  engineText,
  ocrPdfText,
  pdfPageCount,
  decodePng,
}

// ------------------------------------------------------------------------------------ loading

export function parseJsonl(text) {
  const records = []
  let unreadable = 0
  for (const line of text.split('\n')) {
    if (!line.trim()) continue
    try {
      records.push(JSON.parse(line))
    } catch {
      unreadable += 1
    }
  }
  return { records, unreadable }
}

/** One scenario's run, or `{ missing: true }` when it left nothing. */
export function loadRun(root, name, io) {
  const dir = path.join(root, name)
  const scenarioFile = path.join(dir, 'scenario.json')
  const logFile = path.join(dir, 'out', 'e2e.jsonl')
  const exitFile = path.join(dir, 'exit-code.txt')
  const run = {
    name,
    dir,
    outDir: path.join(dir, 'out'),
    workDir: path.join(dir, 'work'),
    steps: [],
    records: [],
    unreadable: 0,
    exitCode: undefined,
    missing: !io.exists(dir),
  }
  if (run.missing) return run
  if (io.exists(scenarioFile)) run.steps = JSON.parse(io.readText(scenarioFile)).steps ?? []
  if (io.exists(logFile)) Object.assign(run, parseJsonl(io.readText(logFile)))
  else run.noLog = true
  if (io.exists(exitFile)) {
    const code = Number.parseInt(io.readText(exitFile).trim(), 10)
    if (Number.isFinite(code)) run.exitCode = code
  }
  return run
}

// ------------------------------------------------------------------------------------ results

const pass = (evidence) => ({ status: 'PASS', evidence })
const fail = (evidence) => ({ status: 'FAIL', evidence })
const unverified = (evidence) => ({ status: 'UNVERIFIED', evidence })

const clip = (text, max = 200) => (text.length > max ? `${text.slice(0, max - 3)}...` : text)
const around = (text, needle) => {
  const at = text.indexOf(needle)
  const from = Math.max(0, at - 20)
  return JSON.stringify(text.slice(from, at + needle.length + 20))
}
const get = (value, dotted) =>
  dotted
    .split('.')
    .reduce((node, key) => (node === undefined || node === null ? undefined : node[key]), value)
const asText = (value) =>
  typeof value === 'string' ? value : (JSON.stringify(value) ?? 'undefined')

/** The record of the first step of this op (and name), or why there is none. */
function recordFor(run, match) {
  const index = run.steps.findIndex(match)
  if (index < 0) return { problem: 'the scenario has no such step' }
  const record = run.records[index]
  if (!record)
    return { problem: `step ${index} never ran (the log has ${run.records.length} records)` }
  if (record.op !== run.steps[index].op) {
    return {
      problem: `step ${index} is ${run.steps[index].op} in the scenario but ${record.op} in the log`,
    }
  }
  return { index, record }
}

// ---------------------------------------------------------------------------------- evaluators

function runCheck(run) {
  if (run.missing) return fail('the scenario was not run (no folder)')
  const problems = []
  if (run.noLog) problems.push('no e2e.jsonl')
  const total = run.steps.length
  if (run.records.length < total) {
    problems.push(
      `missing steps ${run.records.length}..${total - 1} (${run.records.length} of ${total} records)`,
    )
  }
  run.records.forEach((record, index) => {
    const step = run.steps[index]
    if (step && record.op !== step.op)
      problems.push(`step ${index} is ${step.op} but the log says ${record.op}`)
    else if (record.ok !== true)
      problems.push(`step ${index} ${record.op} failed: ${record.error ?? 'no error given'}`)
  })
  if (run.unreadable > 0) problems.push(`${run.unreadable} unreadable log lines`)
  if (run.exitCode === undefined) problems.push('no exit status recorded')
  else if (run.exitCode !== 0) {
    const meaning = { 2: 'refused to run', 3: 'a step could not run', 124: 'passed its deadline' }[
      run.exitCode
    ]
    problems.push(`exit status ${run.exitCode}${meaning ? ` (${meaning})` : ''}`)
  }
  if (problems.length > 0) return fail(clip(problems.join('; '), 600))
  const ms = run.records.reduce((sum, record) => sum + (record.ms ?? 0), 0)
  return pass(`${total} steps ran and succeeded in ${ms} ms, exit 0`)
}

function evalQuery(run, check) {
  const found = recordFor(run, (step) => step.op === 'query' && step.as === check.as)
  if (found.problem) return fail(`query ${check.as}: ${found.problem}`)
  const { index, record } = found
  if (record.ok !== true)
    return fail(`query ${check.as} (step ${index}) failed: ${record.error ?? 'no error given'}`)
  const subject = check.path ? get(record.value, check.path) : record.value
  const where = `query ${check.as} (step ${index})${check.path ? ` .${check.path}` : ''}`
  if ('equals' in check) {
    return subject === check.equals
      ? pass(`${where} = ${JSON.stringify(subject)}`)
      : fail(
          `${where} = ${clip(JSON.stringify(subject) ?? 'undefined')}, wanted ${JSON.stringify(check.equals)}`,
        )
  }
  if ('min' in check) {
    return typeof subject === 'number' && subject >= check.min
      ? pass(`${where} = ${subject}`)
      : fail(
          `${where} = ${clip(JSON.stringify(subject) ?? 'undefined')}, wanted at least ${check.min}`,
        )
  }
  const text = nfc(asText(subject))
  const needle = nfc(check.contains)
  return text.includes(needle)
    ? pass(`${where} contains ${around(text, needle)}`)
    : fail(`${where} lacks ${JSON.stringify(check.contains)}: ${clip(text)}`)
}

async function evalDisk(run, check, io) {
  const file = path.join(run.workDir, check.file)
  if (!io.exists(file)) return fail(`${check.file} is missing from the work folder`)
  const needle = nfc(check.contains)
  const size = io.size(file)
  let text
  try {
    text = nfc(await io.independentText(file))
  } catch (error) {
    return fail(`${check.file} (${size} bytes) cannot be read back: ${error.message}`)
  }
  if (!text.includes(needle)) {
    return fail(
      `${check.file} (${size} bytes) lacks ${JSON.stringify(check.contains)} in an independent read of its ${text.length} characters`,
    )
  }
  let engine = 'repo parser skipped'
  if (check.engine !== false) {
    const parsed = await io.engineText(file)
    if (parsed.ok && nfc(parsed.text).includes(needle)) engine = 'repo parser found it too'
    else if (parsed.ok) {
      return fail(
        `${check.file}: the zip/OLE reader found ${JSON.stringify(check.contains)} but the repo parser's text lacks it`,
      )
    } else if (parsed.unavailable) engine = `repo parser did not run (${clip(parsed.error, 120)})`
    else {
      return fail(
        `${check.file}: the zip/OLE reader found the text but the repo parser refuses the file: ${clip(parsed.error ?? '', 160)}`,
      )
    }
  }
  return pass(
    `${check.file} (${size} bytes): independent read found ${around(text, needle)}; ${engine}`,
  )
}

async function evalPdf(run, check, io) {
  const file = path.join(run.workDir, check.file)
  if (!io.exists(file)) return fail(`${check.file} was not written`)
  const size = io.size(file)
  let pages
  try {
    pages = await io.pdfPageCount(file)
  } catch (error) {
    return fail(`${check.file} (${size} bytes) is not a readable PDF: ${error.message}`)
  }
  return pages >= check.minPages
    ? pass(`${check.file}: ${size} bytes, ${pages} page(s)`)
    : fail(`${check.file}: ${pages} page(s), wanted at least ${check.minPages}`)
}

async function evalPdfText(run, check, io) {
  const file = path.join(run.workDir, check.file)
  if (!io.exists(file)) return fail(`${check.file} was not written`)
  const parsed = await io.engineText(file)
  if (!parsed.ok)
    return unverified(
      `no text could be read from ${check.file}: ${clip(parsed.error ?? 'unknown', 160)}`,
    )
  let text = nfc(parsed.text)
  let source = 'text'
  if (text.trim() === '' && check.ocrFallback && typeof io.ocrPdfText === 'function') {
    const recognized = await io.ocrPdfText(file)
    if (recognized.ok && nfc(recognized.text).trim() !== '') {
      text = nfc(recognized.text)
      source = 'OCR text'
    }
  }
  // A printed page wraps a long line where it likes, also inside the text (a slide title
  // breaks after a hyphen): the text is on the page, across two lines. Only line breaks are
  // taken out; a blank inside a line still makes it another text.
  const unwrapped = text.replace(/[ \t]*\r?\n[ \t]*/g, '')
  const ocrCompact = source === 'OCR text' ? compact(text) : null
  const needles = Array.isArray(check.contains) ? check.contains : [check.contains]
  for (const raw of needles) {
    const needle = nfc(raw)
    if (
      text.includes(needle) ||
      unwrapped.includes(needle) ||
      (ocrCompact !== null && ocrCompact.includes(compact(needle)))
    )
      continue
    return text.trim() === ''
      ? unverified(
          `${check.file} has no extractable text (fonts without a text map, or an image-only print)`,
        )
      : fail(
          `${check.file} ${source} lacks ${JSON.stringify(raw)}: ${clip(text.replace(/\s+/g, ' '))}`,
        )
  }
  const primary = nfc(needles[0])
  if (text.includes(primary))
    return pass(`${check.file} ${source} contains ${around(text, primary)}`)
  if (unwrapped.includes(primary))
    return pass(
      `${check.file} ${source} contains ${around(unwrapped, primary)}, wrapped over a line break on the page`,
    )
  return pass(
    `${check.file} ${source} contains ${around(ocrCompact, compact(primary))} (OCR whitespace normalized)`,
  )
}

function evalScreenshot(run, check, io) {
  const file = path.join(run.outDir, `${check.name}.png`)
  if (!io.exists(file)) return fail(`${check.name}.png was not written`)
  let image
  try {
    image = io.decodePng(io.readBytes(file))
  } catch (error) {
    return fail(`${check.name}.png cannot be decoded: ${error.message}`)
  }
  const colors = new Set()
  const stepX = Math.max(1, Math.floor(image.width / 48))
  const stepY = Math.max(1, Math.floor(image.height / 48))
  for (let y = 0; y < image.height; y += stepY) {
    for (let x = 0; x < image.width; x += stepX) colors.add(image.pixel(x, y).join(','))
  }
  const evidence = `${check.name}.png ${image.width}x${image.height}, ${colors.size} distinct sampled colors`
  if (image.width < 200 || image.height < 200) return fail(`${evidence}: too small to be a window`)
  return colors.size >= 8 ? pass(evidence) : fail(`${evidence}: the window is blank`)
}

function evalStepMs(run, check) {
  const indexes = run.steps
    .map((step, index) => (step.op === check.op ? index : -1))
    .filter((index) => index >= 0)
  const index = indexes[check.nth - 1]
  if (index === undefined) return fail(`the scenario has no ${check.op} number ${check.nth}`)
  const record = run.records[index]
  if (!record) return fail(`${check.op} number ${check.nth} (step ${index}) never ran`)
  if (record.ok !== true)
    return fail(
      `${check.op} number ${check.nth} (step ${index}) failed: ${record.error ?? 'no error given'}`,
    )
  return record.ms <= check.max
    ? pass(
        `${check.op} number ${check.nth} (step ${index}) took ${record.ms} ms, bound ${check.max} ms`,
      )
    : fail(
        `${check.op} number ${check.nth} (step ${index}) took ${record.ms} ms, bound ${check.max} ms`,
      )
}

/** Whitespace does not count: the two sides lay the same words out in their own lines. */
const compact = (text) => nfc(text).replace(/\s+/g, '')

/**
 * The print panel the macOS shell showed, as its e2e hook logged it to e2e-dialogs.jsonl: the
 * sheet attached, answered `cancel`, closed by its own Cancel button (`printClosed`; a forced
 * `endSheet` is only cleanup), and the print operation ended without printing (`printDone`).
 */
function evalPrintPanel(run, io) {
  const file = path.join(run.outDir, 'e2e-dialogs.jsonl')
  if (!io.exists(file)) return fail('no e2e-dialogs.jsonl: the print panel was never reached')
  const { records } = parseJsonl(io.readText(file))
  const entry = records.find((record) => record.dialog === 'print')
  if (!entry) return fail('the dialog log has no print panel: the print never reached the shell')
  if (!entry.shown?.sheet) return fail(`no sheet was attached to the window: ${asText(entry)}`)
  if (entry.error) return fail(`the panel's answer did not fit: ${entry.error}`)
  if (entry.answer !== 'cancel') return fail(`the panel was not answered: ${asText(entry)}`)
  const closed = records.find((record) => record.dialog === 'printClosed')
  if (closed?.via !== 'cancelButton')
    return fail(`the panel's Cancel button did not close it: ${asText(closed ?? 'no printClosed')}`)
  const done = records.find((record) => record.dialog === 'printDone')
  if (done?.printed !== false)
    return fail(`the print did not end cancelled: ${asText(done ?? 'no printDone')}`)
  const sheet = `${entry.shown.sheet} "${entry.shown.title ?? ''}"`
  return pass(`${sheet} shown, closed by its Cancel button, the print ended unprinted`)
}

/**
 * The structure job against the Electron app's code path on the same PDF (`<dir>/<file>`, which
 * the workflow writes from e2e/ocr-baseline.mts): that path must have recovered every page
 * (status `ocr`), both must show the same page 1 text, and the app's time from the click to the
 * text must be within `ratio` of the baseline's.
 */
function evalOcrBaseline(run, check, io) {
  const found = recordFor(run, (step) => step.op === 'query' && step.as === check.as)
  if (found.problem) return fail(`query ${check.as}: ${found.problem}`)
  const app = found.record.value
  const file = path.join(run.dir, check.file)
  if (!io.exists(file)) return fail(`no ${check.file}: the Electron code path did not run`)
  let baseline
  try {
    baseline = JSON.parse(io.readText(file))
  } catch (error) {
    return fail(`${check.file} is not JSON: ${error.message}`)
  }
  if (baseline.error) return fail(`the Electron code path did not run: ${baseline.error}`)
  const statuses = baseline.statuses ?? []
  if (statuses.length === 0 || statuses.some((status) => status !== 'ocr'))
    return fail(`the Electron code path did not recover every page: ${statuses.join(', ')}`)
  if (typeof app?.text !== 'string' || typeof app?.ms !== 'number')
    return fail(`query ${check.as} has no text and time: ${clip(asText(app))}`)
  if (compact(app.text) !== compact(baseline.text)) {
    return fail(
      `page 1 text differs: app ${JSON.stringify(clip(app.text))}, Electron path ${JSON.stringify(clip(baseline.text))}`,
    )
  }
  const bound = baseline.ms * check.ratio
  const times = `app ${Math.round(app.ms)} ms from the click to the text, Electron path ${Math.round(baseline.ms)} ms, bound ${Math.round(bound)} ms`
  return app.ms <= bound ? pass(`same text; ${times}`) : fail(`same text; ${times}`)
}

// ---------------------------------------------------------------------------------- co-editing

const SOURCE_FILE = /\.(?:ts|tsx|mjs|js|rs)$/

function* walk(dir) {
  let entries
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true })
  } catch {
    return
  }
  for (const entry of entries) {
    if (entry.name === 'node_modules' || entry.name === 'target' || entry.name === 'out') continue
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) yield* walk(full)
    else if (SOURCE_FILE.test(entry.name)) yield full
  }
}

/**
 * Co-editing is a feature of the web bundle: the desktop app the first release replaces had
 * none, and the editors reach a session only through `window.seuCollab`, which one web-platform
 * module installs. G3 therefore asks that no desktop source reaches a session (else a desktop
 * scenario is owed) and that the web job of the `seuoffice` workflow, which runs the collab
 * specs, passed on the same commit. `web` is that job as the workflow found it:
 * `{ sha, run, conclusion }`, or null when no run of it exists for the commit.
 */
export function coeditCheck(repoRoot, web) {
  const definition = path.join(repoRoot, 'packages/web-platform/src/collab-page.ts')
  const definesIt =
    fs.existsSync(definition) && fs.readFileSync(definition, 'utf8').includes('window.seuCollab =')
  const desktopRoots = [
    'apps/shell/src',
    'crates/shell/src',
    'crates/shell/bridge',
    ...(fs.existsSync(path.join(repoRoot, 'apps'))
      ? fs
          .readdirSync(path.join(repoRoot, 'apps'))
          .flatMap((app) => [`apps/${app}/src/main`, `apps/${app}/src/preload`])
      : []),
  ]
  let scanned = 0
  const hits = []
  for (const rel of desktopRoots) {
    for (const file of walk(path.join(repoRoot, rel))) {
      scanned += 1
      if (/seuCollab|@seuoffice\/collab/.test(fs.readFileSync(file, 'utf8')))
        hits.push(path.relative(repoRoot, file))
    }
  }
  const count = (dir, pattern) => {
    try {
      return fs.readdirSync(path.join(repoRoot, dir)).filter((name) => pattern.test(name))
    } catch {
      return []
    }
  }
  const webSpecs = count('apps/web/tests', /^collab.*\.spec\.ts$/)
  const packageTests = count('packages/collab/tests', /\.test\.ts$/)
  if (hits.length > 0) {
    return fail(
      `desktop sources reference co-editing (${hits.slice(0, 3).join(', ')}) but no desktop scenario covers it`,
    )
  }
  if (!definesIt) {
    return unverified(
      'packages/web-platform/src/collab-page.ts does not install window.seuCollab here, so the claim that co-editing is web-only could not be established',
    )
  }
  const tests = `apps/web/tests/collab-*.spec.ts (${webSpecs.length} files), packages/collab/tests (${packageTests.length} files), packages/embed/tests/collab*.test.ts, packages/web-platform/tests/collab-*.test.ts`
  const scope = `co-editing is a web-bundle feature: none of ${scanned} desktop sources (apps/shell, crates/shell, every app's main and preload) reaches window.seuCollab`
  if (!web) {
    return fail(
      `${scope}, and no run of the seuoffice workflow's web job (${tests}) was found for this commit: run it on the same commit first`,
    )
  }
  return web.conclusion === 'success'
    ? pass(`${scope}; the web job of seuoffice run ${web.run} passed on ${web.sha} (${tests})`)
    : fail(
        `${scope}; the web job of seuoffice run ${web.run} on ${web.sha} ended ${web.conclusion}`,
      )
}

// ------------------------------------------------------------------------------------ the run

/** Runs every check of the named scenarios; resolves rows `{ scenario, id, title, status, evidence }`. */
export async function runChecks({
  root,
  scenarios,
  io = realIo,
  repoRoot = REPO_ROOT,
  checks = CHECKS,
  webJob = null,
  coedit = true,
}) {
  const rows = []
  const add = (scenario, id, title, result) => rows.push({ scenario, id, title, ...result })
  for (const name of scenarios) {
    const run = loadRun(root, name, io)
    add(name, `${name}/run`, 'every step ran and succeeded', runCheck(run))
    for (const check of checks.filter((candidate) => candidate.scenario === name)) {
      const result = run.missing ? fail('the scenario was not run') : await evaluate(run, check, io)
      add(name, checkId(check), check.title, result)
    }
  }
  for (const check of checks.filter((candidate) => coedit && candidate.kind === 'coedit')) {
    add('coedit', 'coedit', check.title, coeditCheck(repoRoot, webJob))
  }
  return rows
}

function checkId(check) {
  const subject =
    check.as ?? check.file ?? check.name ?? (check.op ? `${check.op}${check.nth}` : '')
  return `${check.scenario}/${check.kind}${subject ? `:${subject}` : ''}`
}

async function evaluate(run, check, io) {
  switch (check.kind) {
    case 'query':
      return evalQuery(run, check)
    case 'disk':
      return evalDisk(run, check, io)
    case 'pdf':
      return evalPdf(run, check, io)
    case 'pdfText':
      return evalPdfText(run, check, io)
    case 'screenshot':
      return evalScreenshot(run, check, io)
    case 'stepMs':
      return evalStepMs(run, check)
    case 'ocrBaseline':
      return evalOcrBaseline(run, check, io)
    case 'printPanel':
      return evalPrintPanel(run, io)
    default:
      return fail(`unknown check kind ${check.kind}`)
  }
}

export const formatRow = (row) =>
  `${row.status.padEnd(10)} ${row.id.padEnd(40)} ${row.title} | ${row.evidence}`

export function exitCodeOf(rows, strict = false) {
  if (rows.some((row) => row.status === 'FAIL')) return 1
  return strict && rows.some((row) => row.status === 'UNVERIFIED') ? 2 : 0
}

export function summary(rows) {
  const count = (status) => rows.filter((row) => row.status === status).length
  return `${count('PASS')} PASS, ${count('FAIL')} FAIL, ${count('UNVERIFIED')} UNVERIFIED of ${rows.length} checks`
}

export function markdown(rows) {
  const cell = (text) => text.replaceAll('|', '\\|').replaceAll('\n', ' ')
  return [
    `${summary(rows)}`,
    '',
    '| status | check | what | evidence |',
    '| --- | --- | --- | --- |',
    ...rows.map(
      (row) => `| ${row.status} | ${cell(row.id)} | ${cell(row.title)} | ${cell(row.evidence)} |`,
    ),
  ].join('\n')
}

// -------------------------------------------------------------------------------------- main

async function main(argv) {
  const option = (name) => {
    const at = argv.indexOf(name)
    return at >= 0 ? argv[at + 1] : undefined
  }
  const root = option('--root')
  if (!root) {
    console.error(
      'usage: e2e-check.mjs --root <dir> [--scenarios <dir>] [--only a,b] [--os macOS|Windows] [--json out.json] [--markdown out.md] [--web-job web.json] [--strict]',
    )
    return 64
  }
  const scenariosDir =
    option('--scenarios') ??
    path.join(path.dirname(fileURLToPath(import.meta.url)), '../e2e/scenarios')
  const only = option('--only')
    ?.split(',')
    .map((name) => name.trim())
    .filter(Boolean)
  // a scenario with an `os` runs on that runner OS only, so it is not missed on the other
  const os = option('--os')
  const all = fs
    .readdirSync(scenariosDir)
    .filter((file) => file.endsWith('.json'))
    .filter((file) => {
      const scenarioOs = JSON.parse(fs.readFileSync(path.join(scenariosDir, file), 'utf8')).os
      return !os || !scenarioOs || scenarioOs === os
    })
    .map((file) => file.slice(0, -5))
    .sort()
  const scenarios = only && !only.includes('all') ? all.filter((name) => only.includes(name)) : all
  // the web job of the seuoffice workflow on this commit, as the workflow looked it up
  const webFile = option('--web-job')
  const webJob =
    webFile && fs.existsSync(webFile) ? JSON.parse(fs.readFileSync(webFile, 'utf8')) : null
  // a narrowed run (--only some scenarios) leaves the co-editing check to the full one
  const coedit = !only || only.includes('all') || only.includes('coedit')
  const rows = await runChecks({ root, scenarios, webJob, coedit })
  for (const row of rows) console.log(formatRow(row))
  console.log(summary(rows))
  if (option('--json')) fs.writeFileSync(option('--json'), `${JSON.stringify(rows, null, 2)}\n`)
  if (option('--markdown')) fs.writeFileSync(option('--markdown'), `${markdown(rows)}\n`)
  return exitCodeOf(rows, argv.includes('--strict'))
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = await main(process.argv.slice(2))
}
