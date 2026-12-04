import { expect, test, type FrameLocator, type Page } from '@playwright/test'
import { strToU8, zipSync } from 'fflate'

/**
 * Workbooks written the way openpyxl or an ERP export writes them: formulas with no cached
 * value, so every computed value on screen comes from the app's own engines.
 */

const CONTENT_TYPES = (sheets: number) => `<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
${Array.from({ length: sheets }, (_, index) => `<Override PartName="/xl/worksheets/sheet${index + 1}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>`).join('\n')}
<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>`

const ROOT_RELS = `<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>`

const styles = (cellStyles: boolean) => `<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="14"/><name val="Calibri"/></font></fonts>
<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
<borders count="1"><border/></borders>
<cellStyleXfs count="1"><xf/></cellStyleXfs>
<cellXfs count="2"><xf/><xf fontId="1" applyFont="1"><alignment horizontal="center"/></xf></cellXfs>
${cellStyles ? '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>' : ''}
</styleSheet>`

const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;')
const text = (ref: string, value: string, style = 0) =>
  `<c r="${ref}" t="inlineStr"${style ? ` s="${style}"` : ''}><is><t>${escape(value)}</t></is></c>`
const number = (ref: string, value: number) => `<c r="${ref}"><v>${value}</v></c>`
const formula = (ref: string, source: string) => `<c r="${ref}"><f>${escape(source)}</f></c>`
const worksheet = (rows: string[], extra = '') =>
  `<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>${rows.join('')}</sheetData>${extra}</worksheet>`

/**
 * `bare`: no cellStyles part in the styles, as some minimal generators write it.
 * `date1904`: serial dates count from 1904 (workbookPr/@date1904).
 */
function workbook(sheets: { name: string; xml: string }[], bare = false, date1904 = false): Buffer {
  const files: Record<string, Uint8Array> = {
    '[Content_Types].xml': strToU8(CONTENT_TYPES(sheets.length)),
    '_rels/.rels': strToU8(ROOT_RELS),
    'xl/styles.xml': strToU8(styles(!bare)),
    'xl/workbook.xml': strToU8(`<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">${date1904 ? '<workbookPr date1904="1"/>' : ''}<sheets>${sheets
      .map(
        (sheet, index) =>
          `<sheet name="${sheet.name}" sheetId="${index + 1}" r:id="rId${index + 1}"/>`,
      )
      .join('')}</sheets></workbook>`),
    'xl/_rels/workbook.xml.rels': strToU8(`<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${sheets
      .map(
        (_, index) =>
          `<Relationship Id="rId${index + 1}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet${index + 1}.xml"/>`,
      )
      .join(
        '',
      )}<Relationship Id="rId${sheets.length + 1}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>`),
  }
  sheets.forEach((sheet, index) => {
    files[`xl/worksheets/sheet${index + 1}.xml`] = strToU8(sheet.xml)
  })
  return Buffer.from(zipSync(files))
}

const TITLE = 'Monthly sales 2026'

/** A small report: a merged title over A1:F1, a month table with SUM and IF columns, totals */
function monthlySales(): Buffer {
  const rows = [`<row r="1">${text('A1', TITLE, 1)}</row>`]
  rows.push(
    `<row r="3">${['Month', 'A', 'B', 'C', 'Total', 'Goal'].map((head, index) => text(`${'ABCDEF'[index]}3`, head)).join('')}${text('G3', 'Target')}${number('H3', 3000)}</row>`,
  )
  for (let month = 1; month <= 12; month += 1) {
    const r = month + 3
    rows.push(
      `<row r="${r}">${text(`A${r}`, `M${month}`)}${number(`B${r}`, 1200 + month * 37)}${number(`C${r}`, 800 + month * 53)}${number(`D${r}`, 450 + month * 21)}${formula(`E${r}`, `SUM(B${r}:D${r})`)}${formula(`F${r}`, `IF(E${r}>=$H$3,"met","short")`)}</row>`,
    )
  }
  rows.push(`<row r="16">${text('A16', 'Year')}${formula('E16', 'SUM(E4:E15)')}</row>`)
  const costs = [
    `<row r="1">${text('A1', 'Item')}${text('B1', 'Amount')}</row>`,
    `<row r="2">${text('A2', 'Rent')}${number('B2', 1300)}</row>`,
    `<row r="3">${text('A3', 'Share')}${formula('B3', 'B2/Sales!E16')}</row>`,
  ]
  return workbook([
    {
      name: 'Sales',
      xml: worksheet(rows, '<mergeCells count="1"><mergeCell ref="A1:F1"/></mergeCells>'),
    },
    { name: 'Costs', xml: worksheet(costs) },
  ])
}

const BIG_ROWS = 30_000

/** Too many cells to load whole at open: the page streams it and computes its formulas itself */
function largeExport(bare = false, date1904 = false): Buffer {
  const rows = [
    `<row r="1">${['Id', 'Region', 'Item', 'Note', 'Qty', 'Price', 'Amount'].map((head, index) => text(`${'ABCDEFG'[index]}1`, head)).join('')}${text('I1', 'Sum')}${formula('J1', `SUM(G2:G${BIG_ROWS + 1})`)}</row>`,
  ]
  for (let row = 2; row <= BIG_ROWS + 1; row += 1) {
    rows.push(
      `<row r="${row}">${number(`A${row}`, row - 1)}${text(`B${row}`, `R${row % 7}`)}${text(`C${row}`, `I${row % 13}`)}${text(`D${row}`, 'n')}${number(`E${row}`, (row % 9) + 1)}${number(`F${row}`, (row % 5) + 2)}${formula(`G${row}`, `E${row}*F${row}`)}</row>`,
    )
  }
  return workbook([{ name: 'Export', xml: worksheet(rows) }], bare, date1904)
}

const nameBox = (frame: FrameLocator) => frame.locator('input.univer-appearance-none').first()
const sheetsFrame = (page: Page) => {
  const frame = page.frames().find((candidate) => candidate.url().includes('/sheets/'))
  if (!frame) throw new Error('the sheets page is not open')
  return frame
}

async function upload(page: Page, name: string, buffer: Buffer): Promise<FrameLocator> {
  await page.goto('/')
  await page.locator('#edit').setChecked(true)
  await page.setInputFiles('#file', { name, mimeType: 'application/octet-stream', buffer })
  return page.frameLocator('#viewer iframe')
}

/** The value of one cell, read through the page's own selection hook */
async function valueAt(page: Page, cell: string, sheet?: string): Promise<unknown> {
  return sheetsFrame(page).evaluate(
    ({ cell, sheet }) => {
      const control = (window as unknown as Record<string, (request: unknown) => unknown>)
        .__seuofficeControl!
      control({ cmd: 'goto', target: { kind: 'range', range: cell, ...(sheet ? { sheet } : {}) } })
      const reply = control({ cmd: 'selection' }) as {
        status: string
        result?: { values?: unknown[][] }
      }
      return reply.result?.values?.[0]?.[0] ?? null
    },
    { cell, sheet },
  )
}

/** The grid's canvas, the largest one in the page */
async function gridBox(frame: FrameLocator) {
  await expect(frame.locator('canvas').first()).toBeVisible({ timeout: 20_000 })
  let best: { x: number; y: number; width: number; height: number } | null = null
  for (const canvas of await frame.locator('canvas').all()) {
    const box = await canvas.boundingBox()
    if (box && (!best || box.width * box.height > best.width * best.height)) best = box
  }
  if (!best) throw new Error('no grid canvas')
  return best
}

/** The selected range and its first value, read through the page's own selection hook */
async function selection(page: Page): Promise<{ range?: string; value: unknown }> {
  return sheetsFrame(page).evaluate(() => {
    const control = (window as unknown as Record<string, (request: unknown) => unknown>)
      .__seuofficeControl!
    const reply = control({ cmd: 'selection' }) as {
      result?: { range?: string; values?: unknown[][] }
    }
    return { range: reply.result?.range, value: reply.result?.values?.[0]?.[0] ?? null }
  })
}

// the app's own "fully loaded, every cell editable" line
const loaded = (frame: FrameLocator) =>
  frame.locator('footer.status-bar').filter({ hasText: '모두 로드' }).waitFor({ timeout: 30_000 })

// A small workbook loads before the grid can take input; the page says it is in only once a click
// selects the cell under it and typing edits that cell. Repeated: the window was a few hundred ms.
for (const round of [1, 2, 3]) {
  test(`a click and typing the moment the workbook is in land in the clicked cell (${round})`, async ({
    page,
  }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(String(error)))
    const frame = await upload(page, 'monthly-sales.xlsx', monthlySales())
    await loaded(frame)
    const grid = await gridBox(frame)
    // well inside the sheet, far from the merged title
    await page.mouse.click(grid.x + grid.width * 0.55, grid.y + 110)
    const clicked = await selection(page)
    expect(clicked.range).toMatch(/^[B-Z]\d+$/)
    await page.keyboard.type('first-entry')
    await page.keyboard.press('Enter')
    await expect.poll(() => valueAt(page, clicked.range!)).toBe('first-entry')
    expect(await valueAt(page, 'A1')).toBe(TITLE)
    // and the formulas computed meanwhile
    expect(await valueAt(page, 'E4')).toBe(1237 + 853 + 471)
    expect(errors).toEqual([])
  })
}

test('the name box works the moment the workbook is in', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(String(error)))
  const frame = await upload(page, 'monthly-sales.xlsx', monthlySales())
  await loaded(frame)
  await nameBox(frame).fill('C20')
  await nameBox(frame).press('Enter')
  await nameBox(frame).blur()
  await page.keyboard.type('by-name')
  await page.keyboard.press('Enter')
  await expect.poll(() => valueAt(page, 'C20')).toBe('by-name')
  expect(await valueAt(page, 'A1')).toBe(TITLE)
  expect(errors).toEqual([])
})

test('a streamed workbook shows its uncached formulas computed, under its own name', async ({
  page,
}) => {
  test.setTimeout(120_000)
  const frame = await upload(page, 'large-export.xlsx', largeExport())
  await expect(nameBox(frame)).toBeVisible({ timeout: 60_000 })
  // the status line names the host's file, never the engine's scratch copy
  await expect(frame.locator('footer.status-bar')).toContainText('large-export.xlsx')
  await expect.poll(() => valueAt(page, 'G2'), { timeout: 60_000, intervals: [1000] }).toBe(3 * 4)
  expect(await valueAt(page, 'G101')).toBe(3 * 3)
  expect(await valueAt(page, 'J1')).not.toBeNull()
})

test('a streamed workbook the formula engine cannot read says so and stays usable', async ({
  page,
}) => {
  test.setTimeout(120_000)
  const frame = await upload(page, 'minimal-export.xlsx', largeExport(true))
  await expect(nameBox(frame)).toBeVisible({ timeout: 60_000 })
  await expect(frame.locator('footer.status-bar')).toContainText(
    '수식은 여기서 계산할 수 없습니다',
    {
      timeout: 60_000,
    },
  )
  // the viewer's own engine still reads the file: a row far down shows its values
  await expect.poll(() => valueAt(page, 'E20001'), { timeout: 30_000 }).toBe((20001 % 9) + 1)
})

// The formula engine counts dates from 1900 whatever the file says: on a 1904 workbook every
// date it computed would be 1462 days off, so it refuses, and the formula cells keep the file's
// values, not the engine's
test('a streamed workbook on the 1904 date system is not recalculated, and says why', async ({
  page,
}) => {
  test.setTimeout(120_000)
  const frame = await upload(page, 'export-1904.xlsx', largeExport(false, true))
  await expect(nameBox(frame)).toBeVisible({ timeout: 60_000 })
  await expect(frame.locator('footer.status-bar')).toContainText('1904 날짜 체계', {
    timeout: 60_000,
  })
  // an uncached formula stays blank; the file's own values are there
  expect(await valueAt(page, 'G2')).toBeNull()
  expect(await valueAt(page, 'E2')).toBe((2 % 9) + 1)
})

// A small 1904 workbook loads whole, where the grid's own engine would recompute its formulas:
// that engine counts dates from 1900 too, so the file's value (43830, 2024-01-01 in 1904) stays
// rather than the 45292 it would compute
test('a small workbook on the 1904 date system keeps the dates the file computed', async ({
  page,
}) => {
  const cached = (ref: string, source: string, value: number) =>
    `<c r="${ref}"><f>${escape(source)}</f><v>${value}</v></c>`
  const frame = await upload(
    page,
    'dates-1904.xlsx',
    workbook(
      [
        {
          name: 'Dates',
          xml: worksheet([
            `<row r="1">${cached('A1', 'DATE(2024,1,1)', 43830)}${number('B1', 43830)}${cached('C1', 'B1+1', 43831)}</row>`,
          ]),
        },
      ],
      false,
      true,
    ),
  )
  await expect(nameBox(frame)).toBeVisible({ timeout: 60_000 })
  await expect(frame.locator('footer.status-bar')).toContainText('1904 날짜 체계', {
    timeout: 60_000,
  })
  expect(await valueAt(page, 'A1')).toBe(43830)
  expect(await valueAt(page, 'C1')).toBe(43831)
})
