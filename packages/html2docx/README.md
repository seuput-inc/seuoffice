# @seuoffice/html2docx

HTML → DOCX conversion for the HTML app's "Export as Word": the page is rendered
in a real browser, reduced to a document intent tree (headings, paragraphs,
lists, tables, cards, KPI rows, form fields, page backgrounds…) and passed to
the Rust converter in `office-wasm`. The host binds its output to the `docx` library. Only visuals that have no Word
counterpart (charts, icons, decorated boxes) are screenshotted.

See [ARCHITECTURE.md](./ARCHITECTURE.md) for the pipeline, IR and OOXML
mapping.

## Usage

```ts
import { convertHtmlToDocx } from '@seuoffice/html2docx'

const { docx, stats } = await convertHtmlToDocx({ url }, driver, {
  onProgress: ({ stage, pct }) => …,   // load | extract | screenshot | generate
  signal,                               // AbortSignal
})
```

`driver` is a `BrowserDriver` (`src/driver.ts`): the host owns the browser and
supplies a page-like adapter. `src/drivers/playwright.ts` implements it over
playwright-core and a locally installed Chrome for tests and the CLI; the app
supplies an Electron `webContents` implementation. The converter never closes
the driver.

CLI (single file, needs Chrome; `CHROME_PATH` overrides the lookup):

```bash
npx tsx packages/html2docx/tools/cli.ts input.html output.docx --verbose
```

## Layout

- `src/browser/` — in-page code, plain JS kept verbatim: `core/*.js` are slices
  of one `extractIR()` function body (assembled in `src/extract.ts` from `?raw`
  imports), the other files install `__html2docx*` helper globals.
- `src/convert.ts` — orchestration: viewport/authored-width detection, lazy
  image warm-up, extractor injection, element screenshots, generation.
- `crates/doc-converter/src/html/` — screenshot planning, Word layout, styles, fields and numbering.
- `src/generate/` — synchronous WASM calls and the `docx` constructor binding.
- `tests/features.test.ts` — 66 end-to-end cases, each rendering in Chrome.

Build the shared engine with `npm run build:wasm` from the repository root before
running the CLI or tests. The adapter caps each UTF-8 request at 8 MiB.
Screenshot data stays in the host and only image identifiers cross into WASM.
