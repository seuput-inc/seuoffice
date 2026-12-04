import { readFileSync, readdirSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test, type Frame, type Page } from '@playwright/test'
import { strFromU8, strToU8, unzipSync, zipSync, type Zippable } from 'fflate'

const repo = fileURLToPath(new URL('../../..', import.meta.url))
const at = (path: string): string => resolve(repo, path)

/** A small template family: one 61 KB file, Latin only */
const FAMILY = 'Bebas Neue'
const FILE = 'BebasNeue-Regular.ttf'

/** Template font files the page and its frames requested, by file name */
function watchTemplateFonts(page: Page): string[] {
  const fetched: string[] = []
  page.on('request', (request) => {
    const match = /\/template-fonts\/([^/?#]+)$/.exec(new URL(request.url()).pathname)
    if (match) fetched.push(decodeURIComponent(match[1]!))
  })
  return fetched
}

async function open(page: Page, name: string, buffer: Buffer, base = '/'): Promise<Frame> {
  await page.goto(base)
  await page.setInputFiles('#file', { name, buffer, mimeType: 'application/octet-stream' })
  await expect(page.locator('#status')).not.toContainText('여는 중', { timeout: 30_000 })
  await expect(page.locator('#status')).not.toContainText('오류')
  const app = name.slice(name.lastIndexOf('.') + 1)
  const dir = { docx: 'docs', xlsx: 'sheets', pptx: 'slides', hwp: 'hwp', hwpx: 'hwp' }[app]!
  await expect.poll(() => page.frame({ url: new RegExp(`/${dir}/index\\.html`) })).toBeTruthy()
  return page.frame({ url: new RegExp(`/${dir}/index\\.html`) })!
}

/** Status of each face registered under `family` in the frame's document font set */
function faceStatuses(frame: Frame, family: string): Promise<string[]> {
  return frame.evaluate(
    (name) =>
      [...document.fonts]
        .filter((face) => face.family.replace(/^["']|["']$/g, '') === name)
        .map((face) => face.status),
    family,
  )
}

function rezip(path: string, edit: (name: string, text: string) => string): Buffer {
  const entries = unzipSync(readFileSync(path))
  for (const name of Object.keys(entries)) {
    if (!name.endsWith('.xml')) continue
    entries[name] = strToU8(edit(name, strFromU8(entries[name]!)))
  }
  return Buffer.from(zipSync(entries))
}

/** One paragraph set in `family` */
function docxIn(family: string): Buffer {
  const files: Zippable = {
    '[Content_Types].xml': strToU8(
      '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' +
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' +
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' +
        '<Default Extension="xml" ContentType="application/xml"/>' +
        '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>' +
        '</Types>',
    ),
    '_rels/.rels': strToU8(
      '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' +
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>' +
        '</Relationships>',
    ),
    'word/document.xml': strToU8(
      '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' +
        '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>' +
        `<w:p><w:r><w:rPr><w:rFonts w:ascii="${family}" w:hAnsi="${family}"/></w:rPr>` +
        '<w:t>TEMPLATE FONT HEADLINE</w:t></w:r></w:p>' +
        '<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>' +
        '</w:body></w:document>',
    ),
  }
  return Buffer.from(zipSync(files))
}

function firstXlsx(): string {
  const dir = at('apps/sheets/fixtures/generated')
  const name = readdirSync(dir)
    .filter((file) => file.endsWith('.xlsx'))
    .sort()[0]
  if (!name) throw new Error(`no .xlsx in ${dir}`)
  return resolve(dir, name)
}

test('docs draws a paragraph set in a template family with the real face, fetching only it', async ({
  page,
}) => {
  const fetched = watchTemplateFonts(page)
  const frame = await open(page, 'headline.docx', docxIn(FAMILY))
  await expect.poll(() => faceStatuses(frame, FAMILY), { timeout: 20_000 }).toContain('loaded')
  expect([...new Set(fetched)]).toEqual([FILE])
})

test('sheets draws cells in a template family with the real face, fetching only it', async ({
  page,
}) => {
  const fetched = watchTemplateFonts(page)
  // cell A1 styled in the template family; the Normal font stays Calibri
  const styles =
    '<?xml version="1.0" encoding="UTF-8"?>' +
    '<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' +
    '<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font>' +
    `<font><sz val="11"/><name val="${FAMILY}"/></font></fonts>` +
    '<fills count="1"><fill><patternFill patternType="none"/></fill></fills>' +
    '<borders count="1"><border/></borders>' +
    '<cellStyleXfs count="1"><xf fontId="0"/></cellStyleXfs>' +
    '<cellXfs count="2"><xf fontId="0" xfId="0"/><xf fontId="1" xfId="0" applyFont="1"/></cellXfs>' +
    '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>' +
    '</styleSheet>'
  const xlsx = rezip(firstXlsx(), (name, xml) => {
    if (name === 'xl/styles.xml') return styles
    if (name !== 'xl/worksheets/sheet1.xml') return xml
    expect(xml).toContain('<c r="A1" t="inlineStr">')
    return xml.replace('<c r="A1" t="inlineStr">', '<c r="A1" s="1" t="inlineStr">')
  })
  const frame = await open(page, 'cells.xlsx', xlsx)
  await expect.poll(() => faceStatuses(frame, FAMILY), { timeout: 20_000 }).toContain('loaded')
  expect([...new Set(fetched)]).toEqual([FILE])
})

test('slides lays out and draws a theme font from the template set, fetching only it', async ({
  page,
}) => {
  const fetched = watchTemplateFonts(page)
  const pptx = rezip(
    at('packages/pptx-engine/tests/fixtures/01_standard_business.pptx'),
    (_, xml) => xml.replace(/<a:latin typeface="Calibri"/g, `<a:latin typeface="${FAMILY}"`),
  )
  const frame = await open(page, 'deck.pptx', pptx)
  await expect.poll(() => faceStatuses(frame, FAMILY), { timeout: 20_000 }).toContain('loaded')
  expect([...new Set(fetched)]).toEqual([FILE])
})

test('a document that names no template family fetches no template font', async ({ page }) => {
  const fetched = watchTemplateFonts(page)
  const frame = await open(page, 'simple.docx', readFileSync(at('fixtures/generated/simple.docx')))
  await expect(frame.getByText('\u7b2c\u4e00\u6bb5\u3002').first()).toBeVisible()
  expect(fetched).toEqual([])
})

test('the hwp studio loads its old-Hangul face', async ({ page }) => {
  const failures: string[] = []
  page.on('console', (message) => {
    // the studio's own failure line (its word for "failed"), or the browser's failed-resource error
    const failed = message.type() === 'error' || message.text().includes('\uc2e4\ud328')
    const about = `${message.text()} ${message.location().url}`
    if (failed && about.includes('RHWPOldHangul')) failures.push(about)
  })
  await open(page, 'memo.hwp', readFileSync(at('apps/hwp/tests/fixtures/memo.hwp')))
  await expect.poll(() => page.frame({ url: /\/hwp\/studio\// })).toBeTruthy()
  const studio = page.frame({ url: /\/hwp\/studio\// })!
  await expect
    .poll(() => faceStatuses(studio, 'RHWP Old Hangul'), { timeout: 20_000 })
    .toContain('loaded')
  expect(failures).toEqual([])
})

/**
 * Serves the suite under `prefix` (a host that puts it in a folder) and fails
 * every request outside it, so a root-absolute URL in a page shows up as a failure
 */
async function hostUnder(page: Page, prefix: string): Promise<string[]> {
  const outside: string[] = []
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    if (url.hostname !== 'localhost') return route.continue()
    if (!url.pathname.startsWith(prefix)) {
      outside.push(url.pathname)
      return route.abort()
    }
    url.pathname = `/${url.pathname.slice(prefix.length)}`
    try {
      return await route.fulfill({ response: await route.fetch({ url: url.href }) })
    } catch {
      // the page closed while the response was on its way (the test is over); a
      // request the page still waits for fails instead, which the checks report
    }
  })
  return outside
}

/** The faces the studio sets in place of Malgun Gothic and Batang, which the form names */
const STAND_INS = {
  '\ub9d1\uc740 \uace0\ub515': 'Pretendard-Regular.woff2',
  '\ubc14\ud0d5': 'NotoSerifKR-Regular.woff2',
}

for (const base of ['/', '/suite/']) {
  test(`the hwp studio loads its stand-ins for Malgun Gothic and Batang from the bundle (served at ${base})`, async ({
    page,
  }) => {
    const outside = base === '/' ? [] : await hostUnder(page, base)
    // every studio font request and how it ended: a missing file is a 404, or the
    // host's index page where the server falls back to it (an OTS error then)
    const fonts = new Map<string, string>()
    page.on('response', (response) => {
      const match = /\/hwp\/studio\/fonts\/([^/?#]+)$/.exec(new URL(response.url()).pathname)
      if (!match) return
      const type = response.headers()['content-type'] ?? ''
      fonts.set(decodeURIComponent(match[1]!), `${response.status()} ${type}`)
    })
    const failed: string[] = []
    page.on('requestfailed', (request) => {
      failed.push(`${new URL(request.url()).pathname} ${request.failure()?.errorText ?? ''}`)
    })
    const errors: string[] = []
    page.on('console', (message) => {
      // the browser's OTS or failed-resource error, or the studio's own failure lines: "load
      // failed" for one face, and a summary that counts more than zero failures
      const text = message.text()
      const bad =
        /OTS parsing error/.test(text) ||
        message.type() === 'error' ||
        /\ub85c\ub4dc \uc2e4\ud328|[1-9]\d*\uac1c \uc2e4\ud328/.test(text)
      if (bad && /OTS|woff2|font/i.test(`${text} ${message.location().url}`)) errors.push(text)
    })
    await open(
      page,
      'form.hwpx',
      readFileSync(at('apps/hwp/tests/fixtures/generated-form-tables.hwpx')),
      base,
    )
    await expect.poll(() => page.frame({ url: /\/hwp\/studio\// })).toBeTruthy()
    const studio = page.frame({ url: /\/hwp\/studio\// })!
    expect(new URL(studio.url()).pathname.startsWith(`${base}hwp/studio/`)).toBe(true)
    // the faces themselves, not just their files: each one parsed and is ready to draw with
    for (const family of Object.keys(STAND_INS)) {
      await expect
        .poll(() => faceStatuses(studio, family), { timeout: 20_000, message: family })
        .toContain('loaded')
      expect(await faceStatuses(studio, family), family).not.toContain('error')
    }
    expect([...fonts.keys()]).toEqual(expect.arrayContaining(Object.values(STAND_INS)))
    // every file the studio asked for is in the bundle (all failures listed at once)
    const missing = [...fonts].filter(([, outcome]) => !/^200 (?!text\/html)/.test(outcome))
    expect(missing).toEqual([])
    expect(failed).toEqual([])
    expect(outside).toEqual([])
    expect(errors).toEqual([])
  })
}
