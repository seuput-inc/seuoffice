import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import JSZip from 'jszip'
import { describe, expect, it } from 'vitest'
import { parseDocx } from '@seuoffice/docx-engine'
import { convertLegacyDocToDocx } from '../src/index'
import {
  SYNTHETIC_TEXT_OFFSET,
  buildSyntheticDoc,
  encodeListParagraphPapx,
  encodePapxFkp,
  encodeSprm,
  encodeTDefTableOperand,
  encodeTapSprm,
  encodeTableCellPapx,
  encodeTableRowPapx,
  type SyntheticPapxEntry,
  type SyntheticFloatingShape,
  type SyntheticListDefinition,
  type SyntheticTableRow,
} from './helpers/synthetic-doc'

function concat(...parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0))
  let offset = 0
  for (const part of parts) {
    out.set(part, offset)
    offset += part.length
  }
  return out
}

function fixtureBytes(name: string): Uint8Array {
  return new Uint8Array(readFileSync(fileURLToPath(new URL('./fixtures/' + name, import.meta.url))))
}

async function documentXml(docx: Uint8Array): Promise<string> {
  const zip = await JSZip.loadAsync(docx)
  return zip.file('word/document.xml')!.async('string')
}

/**
 * Build a synthetic .doc whose body text holds the given table rows: each
 * cell ends with a cell mark and each row with the extra row-end mark, and the
 * corresponding PAPX entries carry the cell/row TAP sprms.
 */
function syntheticTableDoc(options: {
  rows: SyntheticTableRow[]
  afterText?: string
  itap?: number
  rowPapxOverride?: Array<Uint8Array | undefined>
  dataStream?: Uint8Array
  /** extra PAPX sprms appended to cell [row][cell] */
  cellSprms?: Array<Array<Uint8Array | undefined>>
  lists?: SyntheticListDefinition[]
  floatingShapes?: SyntheticFloatingShape[]
}): Uint8Array {
  const itap = options.itap ?? 1
  let text = ''
  const entries: SyntheticPapxEntry[] = []
  options.rows.forEach((row, rowIndex) => {
    const cellCount = row.gridWidths.length
    for (let cellIndex = 0; cellIndex < cellCount; cellIndex++) {
      const startCp = text.length
      const cellText = row.texts?.[cellIndex] ?? 'C' + (rowIndex + 1) + (cellIndex + 1)
      text += cellText + '\u0007'
      entries.push({
        fcStart: SYNTHETIC_TEXT_OFFSET + startCp * 2,
        fcEnd: 0,
        istd: 0,
        grpprl: concat(
          encodeTableCellPapx(itap),
          options.cellSprms?.[rowIndex]?.[cellIndex] ?? new Uint8Array(0),
        ),
      })
    }
    const rowEndCp = text.length
    text += '\u0007'
    entries.push({
      fcStart: SYNTHETIC_TEXT_OFFSET + rowEndCp * 2,
      fcEnd: 0,
      istd: 0,
      grpprl: options.rowPapxOverride?.[rowIndex] ?? encodeTableRowPapx(row, itap),
    })
  })
  text += options.afterText ?? 'After table\r'
  entries.sort((left, right) => left.fcStart - right.fcStart)
  entries.forEach((entry, index) => {
    entry.fcEnd =
      index + 1 < entries.length
        ? entries[index + 1]!.fcStart
        : SYNTHETIC_TEXT_OFFSET + text.length * 2
  })
  return buildSyntheticDoc({
    pieces: [{ text }],
    papxFkpPages: [encodePapxFkp(entries)],
    ...(options.dataStream ? { dataStream: options.dataStream } : {}),
    ...(options.lists ? { lists: options.lists } : {}),
    ...(options.floatingShapes ? { floatingShapes: options.floatingShapes } : {}),
  })
}

describe('table.doc: reconstruction and writer output', () => {
  it('writes a real w:tbl at the table position, then the paragraph after it', async () => {
    const { docx, warnings } = await convertLegacyDocToDocx(fixtureBytes('table.doc'))
    const xml = await documentXml(docx)
    expect(xml).toContain('<w:tbl>')
    expect(xml).toContain(
      '<w:tblGrid><w:gridCol w:w="2880"/><w:gridCol w:w="2880"/><w:gridCol w:w="2880"/></w:tblGrid>',
    )
    expect(xml).toContain('<w:tblBorders>')
    expect(xml.match(/<w:tr>/g)).toHaveLength(2)
    expect(xml.match(/<w:tc>/g)).toHaveLength(6)
    const cellTexts = [...xml.matchAll(/<w:t(?: [^>]*)?>([^<]*)<\/w:t>/g)].map((match) => match[1])
    expect(cellTexts.slice(0, 6)).toEqual(['C11', 'C12', 'C13', 'C21', 'C22', 'C23'])
    expect(xml.indexOf('After table')).toBeGreaterThan(xml.indexOf('</w:tbl>'))
    expect(warnings.some((warning) => warning.includes('cell paragraph formatting'))).toBe(false)
    expect(warnings.some((warning) => warning.includes('tables are flattened'))).toBe(false)
    const parsed = await parseDocx(docx)
    expect(parsed.blocks.some((block) => block.type === 'table')).toBe(true)
    expect(JSON.stringify(parsed.blocks)).toContain('C11')
  })
})

describe('rich.doc: merged first row plus kept honest warnings', () => {
  it('writes gridSpan 2, keeps the text order, and reports the remaining gaps', async () => {
    const { docx, warnings } = await convertLegacyDocToDocx(fixtureBytes('rich.doc'))
    const xml = await documentXml(docx)
    expect(xml).toContain('<w:gridSpan w:val="2"/>')
    expect(xml.indexOf('Merged header')).toBeLessThan(xml.indexOf('R1C3'))
    expect(xml.indexOf('R1C3')).toBeLessThan(xml.indexOf('R2C1'))
    expect(xml.indexOf('R3C3')).toBeLessThan(xml.indexOf('Image below:'))
    expect(warnings.some((warning) => warning.includes('images are not converted'))).toBe(false)
    expect(warnings.some((warning) => warning.includes('hyperlinks are not converted'))).toBe(false)
    expect(warnings.some((warning) => warning.includes('lists are not converted'))).toBe(false)
    expect(warnings.some((warning) => warning.includes('tables are flattened'))).toBe(false)
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })
})

describe('synthetic tables', () => {
  it('emits header rows, cantSplit and row heights in the writer', async () => {
    const bytes = syntheticTableDoc({
      rows: [
        {
          gridWidths: [1000, 1000],
          cells: [{}, {}],
          texts: ['H1', 'H2'],
          header: true,
          cantSplit: true,
          rowHeightTwips: 720,
          tableBorders: true,
        },
      ],
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = await documentXml(docx)
    expect(xml).toContain('<w:tblHeader/>')
    expect(xml).toContain('<w:cantSplit/>')
    expect(xml).toContain('<w:trHeight w:val="720" w:hRule="atLeast"/>')
    expect(xml).toContain('<w:tblBorders>')
  })

  it('writes the TAP position sprms as w:tblpPr', async () => {
    const row: SyntheticTableRow = { gridWidths: [1000, 1000], cells: [{}, {}] }
    const bytes = syntheticTableDoc({
      rows: [row],
      rowPapxOverride: [
        concat(
          encodeTableRowPapx(row),
          encodeSprm(0x360d, [0xa0]), // TPc: vertical text, horizontal page
          encodeSprm(0x940e, [0x5d, 0x10]), // TDxaAbs 4189
          encodeSprm(0x940f, [0x3d, 0x00]), // TDyaAbs 61
          encodeSprm(0x9410, [0x8e, 0x00]), // TDxaFromText 142
          encodeSprm(0x941e, [0x8e, 0x00]), // TDxaFromTextRight 142
          encodeSprm(0x3465, [0x01]), // TFNoAllowOverlap
        ),
      ],
    })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain(
      '<w:tblPr><w:tblpPr w:leftFromText="142" w:rightFromText="142" w:vertAnchor="text"' +
        ' w:horzAnchor="page" w:tblpX="4189" w:tblpY="61"/><w:tblOverlap w:val="never"/><w:tblW',
    )
  })

  it('keeps a table inline when only sprmTFNoAllowOverlap or clearance is set', async () => {
    const row: SyntheticTableRow = { gridWidths: [1000, 1000], cells: [{}, {}] }
    const bytes = syntheticTableDoc({
      rows: [row],
      rowPapxOverride: [
        concat(
          encodeTableRowPapx(row),
          encodeSprm(0x3465, [0x01]),
          encodeSprm(0x9410, [0x8e, 0x00]),
        ),
      ],
    })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).not.toContain('<w:tblpPr')
    expect(xml).not.toContain('<w:tblOverlap')
  })

  it('turns the paragraph frame of a Word 97 framed table into w:tblpPr and drops the cell frames', async () => {
    // right-aligned to the margin, 192 twips below the anchor paragraph, 141 twips from text
    const frame = concat(
      encodeSprm(0x8418, [0xf8, 0xff]),
      encodeSprm(0x8419, [0xc0, 0x00]),
      encodeSprm(0x261b, [0x60]),
      encodeSprm(0x2423, [0x02]),
      encodeSprm(0x842f, [0x8d, 0x00]),
    )
    const bytes = syntheticTableDoc({
      rows: [{ gridWidths: [1000, 1000], cells: [{}, {}] }],
      cellSprms: [[frame, frame]],
    })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain(
      '<w:tblpPr w:leftFromText="141" w:rightFromText="141" w:vertAnchor="text" w:horzAnchor="margin" w:tblpXSpec="right" w:tblpY="192"/>',
    )
    expect(xml).not.toContain('<w:framePr')
  })

  it('writes a positioned paragraph as w:framePr after the keep flags', async () => {
    const grpprl = concat(
      encodeSprm(0x2406, [0x01]), // keepNext
      encodeSprm(0x8418, [0x96, 0x03]), // x 918
      encodeSprm(0x8419, [0x11, 0x3b]), // y 15121
      encodeSprm(0x261b, [0x90]), // page / page
    )
    const bytes = buildSyntheticDoc({
      pieces: [{ text: 'Funding\rBody\r' }],
      papxFkpPages: [
        encodePapxFkp([
          { fcStart: SYNTHETIC_TEXT_OFFSET, fcEnd: SYNTHETIC_TEXT_OFFSET + 16, grpprl },
          {
            fcStart: SYNTHETIC_TEXT_OFFSET + 16,
            fcEnd: SYNTHETIC_TEXT_OFFSET + 26,
            defaults: true,
          },
        ]),
      ],
    })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain(
      '<w:pPr><w:keepNext/><w:framePr w:wrap="auto" w:vAnchor="page" w:hAnchor="page" w:x="918" w:y="15121"/>',
    )
    expect(xml.match(/<w:framePr/g)).toHaveLength(1)
  })

  it('writes vertical merges as vMerge restart/continue', async () => {
    const bytes = syntheticTableDoc({
      rows: [
        { gridWidths: [2000], cells: [{ rgf: 0x0060 }], texts: ['V'] },
        { gridWidths: [2000], cells: [{ rgf: 0x0020 }], texts: [''] },
      ],
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = await documentXml(docx)
    expect(xml).toContain('<w:vMerge w:val="restart"/>')
    expect(xml).toContain('<w:vMerge/>')
  })

  it('flattens cell borders into tcBorders but keeps the table border set', async () => {
    const bytes = syntheticTableDoc({
      rows: [
        {
          gridWidths: [1000],
          cells: [{ borders: { top: true, left: false, bottom: false, right: true } }],
          texts: ['A'],
        },
      ],
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = await documentXml(docx)
    expect(xml).toContain('<w:tcBorders><w:top')
    expect(xml).toContain('<w:right')
    expect(xml).not.toContain(
      '<w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tcBorders><w:p>',
    )
  })

  it('keeps multiple paragraphs inside one cell', async () => {
    const bytes = syntheticTableDoc({
      rows: [{ gridWidths: [2000], cells: [{}], texts: ['A\rB'] }],
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = await documentXml(docx)
    const tableXml = xml.slice(xml.indexOf('<w:tbl>'), xml.indexOf('</w:tbl>'))
    expect(tableXml.match(/<w:p>/g) ?? []).toHaveLength(2)
  })

  it('rebuilds a nested table (itap 2) inside the outer cell, before the following paragraphs', async () => {
    // outer cell 1: "Intro", inner table [A | B] (inner marks are paragraph marks), "After"
    const texts = ['Intro\r', 'A\r', 'B\r', '\r', 'After\u0007', 'C2\u0007', '\u0007', 'Tail\r']
    const innerRow: SyntheticTableRow = { gridWidths: [1000, 1500], cells: [{}, {}] }
    const outerRow: SyntheticTableRow = { gridWidths: [3000, 2000], cells: [{}, {}] }
    const inner = (extra: Uint8Array[]): Uint8Array =>
      concat(encodeSprm(0x2416, [1]), encodeSprm(0x6649, [2, 0, 0, 0]), ...extra)
    const grpprls = [
      encodeTableCellPapx(1),
      inner([encodeSprm(0x244b, [1])]),
      inner([encodeSprm(0x244b, [1])]),
      inner([
        encodeSprm(0x244b, [1]),
        encodeSprm(0x244c, [1]),
        encodeTapSprm(0x08, encodeTDefTableOperand(innerRow)),
      ]),
      encodeTableCellPapx(1),
      encodeTableCellPapx(1),
      encodeTableRowPapx(outerRow),
      new Uint8Array(0),
    ]
    const entries: SyntheticPapxEntry[] = []
    let text = ''
    texts.forEach((part, index) => {
      const fcStart = SYNTHETIC_TEXT_OFFSET + text.length * 2
      text += part
      entries.push({
        fcStart,
        fcEnd: SYNTHETIC_TEXT_OFFSET + text.length * 2,
        istd: 0,
        grpprl: grpprls[index]!,
      })
    })
    const bytes = buildSyntheticDoc({ pieces: [{ text }], papxFkpPages: [encodePapxFkp(entries)] })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = await documentXml(docx)
    expect(xml.match(/<w:tbl>/g)).toHaveLength(2)
    const intro = xml.indexOf('Intro')
    const innerOpen = xml.indexOf('<w:tbl>', intro)
    const innerClose = xml.indexOf('</w:tbl>')
    expect(intro).toBeGreaterThan(xml.indexOf('<w:tc>'))
    expect(innerOpen).toBeGreaterThan(intro)
    expect(innerClose).toBeGreaterThan(innerOpen)
    expect(xml.indexOf('After')).toBeGreaterThan(innerClose)
    const parsed = await parseDocx(docx)
    expect(JSON.stringify(parsed)).toContain('After')
  })

  it('keeps the good rows as a table when a later row has no TDefTable', async () => {
    const good: SyntheticTableRow = { gridWidths: [1000, 1000], cells: [{}, {}], texts: ['A', 'B'] }
    const bad: SyntheticTableRow = { gridWidths: [1000, 1000], cells: [{}, {}], texts: ['C', 'D'] }
    const sprms = new Uint8Array([...encodeSprm(0x2416, [1]), ...encodeSprm(0x2417, [1])])
    const bytes = syntheticTableDoc({ rows: [good, bad], rowPapxOverride: [undefined, sprms] })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml.match(/<w:tr>/g)).toHaveLength(1)
    expect(xml).toContain('>C<')
  })

  it('keeps list membership and indents of paragraphs inside a cell', async () => {
    const bytes = syntheticTableDoc({
      rows: [{ gridWidths: [3000, 3000], cells: [{}, {}], texts: ['Step one', 'plain'] }],
      cellSprms: [[concat(encodeListParagraphPapx(1), encodeSprm(0x840f, [0xa4, 0x01]))]],
      lists: [{ lsid: 1, simple: true, levels: [{ numberFormat: 0, levelText: '\u0000.' }] }],
    })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    const firstCell = xml.slice(xml.indexOf('<w:tc>'), xml.indexOf('</w:tc>'))
    expect(firstCell).toContain('<w:numId w:val="101"/>')
    expect(firstCell).toContain('w:left="420"')
    const numbering = await (
      await JSZip.loadAsync((await convertLegacyDocToDocx(bytes)).docx)
    )
      .file('word/numbering.xml')!
      .async('string')
    expect(numbering).toContain('<w:num w:numId="101">')
  })

  it('anchors a floating picture inside the cell paragraph that holds its anchor', async () => {
    const png = Uint8Array.from([
      0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0, 0, 0,
      0,
    ])
    const bytes = syntheticTableDoc({
      rows: [{ gridWidths: [3000, 3000], cells: [{}, {}], texts: ['Logo \u0008', 'plain'] }],
      floatingShapes: [
        { story: 'body', cp: 5, rect: [0, 0, 1440, 720], blip: { kind: 'png', bytes: png } },
      ],
    })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    const firstCell = xml.slice(xml.indexOf('<w:tc>'), xml.indexOf('</w:tc>'))
    expect(firstCell).toContain('<wp:anchor')
    expect(firstCell).toContain('<wp:extent cx="914400" cy="457200"/>')
  })

  it('writes the Brc80 line style, width and color of table and cell borders', async () => {
    const line = (width: number, type: number, ico = 0) => [width, type, ico, 0]
    const tableBorders = encodeTapSprm(0x05, [
      ...line(18, 3),
      ...line(18, 3),
      ...line(18, 3),
      ...line(18, 3),
      ...line(0, 0),
      ...line(0, 0),
    ])
    const row: SyntheticTableRow = { gridWidths: [3000], cells: [{}], texts: ['A'] }
    const sprms = concat(
      encodeSprm(0x2416, [1]),
      encodeSprm(0x2417, [1]),
      encodeTapSprm(0x08, encodeTDefTableOperand(row)),
      tableBorders,
      encodeTapSprm(0x20, [0, 1, 0x04, ...line(6, 7, 6)]),
    )
    const bytes = syntheticTableDoc({ rows: [row], rowPapxOverride: [sprms] })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain('<w:top w:val="double" w:sz="18" w:space="0" w:color="auto"/>')
    expect(xml).toContain('<w:bottom w:val="dashed" w:sz="6" w:space="0" w:color="FF0000"/>')
  })
  it('writes exact row heights for a negative sprmTDyaRowHeight', async () => {
    const bytes = syntheticTableDoc({
      rows: [{ gridWidths: [1000, 1000], cells: [{}, {}], rowHeightTwips: -480 }],
    })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain('<w:trHeight w:val="480" w:hRule="exact"/>')
  })

  it('reads cell vertical alignment from the TC80 bits and sprmTVertAlign', async () => {
    const row: SyntheticTableRow = {
      gridWidths: [1000, 1000, 1000],
      cells: [{ rgf: 0x0080 }, { rgf: 0x0100 }, {}],
      texts: ['A', 'B', 'C'],
    }
    const sprms = concat(
      encodeTableRowPapx(row),
      encodeTapSprm(0x2c, [2, 3, 1]), // sprmTVertAlign: cell 2 centered
    )
    const bytes = syntheticTableDoc({ rows: [row], rowPapxOverride: [sprms] })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain('<w:vAlign w:val="center"/>')
    expect(xml).toContain('<w:vAlign w:val="bottom"/>')
  })

  it('shades cells from sprmTDefTableShd80, letting the full Shd win over it', async () => {
    const row: SyntheticTableRow = { gridWidths: [1000, 1000], cells: [{}, {}], texts: ['A', 'B'] }
    // Shd80: icoBack 16 (light gray) for cell 0, none for cell 1
    const shd80 = encodeTapSprm(0x09, [0x00, 0x02, 0x00, 0x00])
    // Shd: cell 0 fill B3B3B3 (fore auto, ipat clear); cell 1 solid black foreground
    const shd = encodeTapSprm(0x12, [
      ...[0, 0, 0, 0xff, 0xb3, 0xb3, 0xb3, 0, 0, 0],
      ...[0, 0, 0, 0, 0xff, 0xff, 0xff, 0, 1, 0],
    ])
    const sprms = concat(
      encodeTableRowPapx(row),
      shd80,
      shd,
      encodeTapSprm(0x70, [0, 0, 0, 0xff, 1, 2, 3, 0, 0, 0]),
    )
    const bytes = syntheticTableDoc({ rows: [row], rowPapxOverride: [sprms] })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain('<w:shd w:val="clear" w:color="auto" w:fill="B3B3B3"/>')
    expect(xml).toContain('<w:shd w:val="solid" w:color="000000" w:fill="FFFFFF"/>')
  })

  it('writes table cell margins from sprmTDxaGapHalf, sprmTCellPaddingDefault and sprmTCellPadding', async () => {
    const row: SyntheticTableRow = { gridWidths: [1000, 1000], cells: [{}, {}], texts: ['A', 'B'] }
    const sprms = concat(
      encodeTapSprm(0x02, [99, 0]), // sprmTDxaGapHalf
      encodeTableRowPapx(row),
      encodeTapSprm(0x34, [0, 1, 0x05, 3, 40, 0]), // default top/bottom 40
      encodeTapSprm(0x32, [1, 2, 0x02, 3, 200, 0]), // cell 1 left 200
    )
    const xml = await documentXml(
      (await convertLegacyDocToDocx(syntheticTableDoc({ rows: [row], rowPapxOverride: [sprms] })))
        .docx,
    )
    expect(xml).toContain(
      '<w:tblCellMar><w:top w:w="40" w:type="dxa"/><w:left w:w="99" w:type="dxa"/>' +
        '<w:bottom w:w="40" w:type="dxa"/><w:right w:w="99" w:type="dxa"/></w:tblCellMar>',
    )
    expect(xml).toContain('<w:tcMar><w:left w:w="200" w:type="dxa"/></w:tcMar>')
  })

  it('writes Word default cell margins when the row carries none', async () => {
    const bytes = syntheticTableDoc({ rows: [{ gridWidths: [1000], cells: [{}] }] })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain(
      '<w:tblCellMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar>',
    )
  })

  it('writes paragraph shading (sprmPShd) inside table cells', async () => {
    const row: SyntheticTableRow = { gridWidths: [1000], cells: [{}], texts: ['Title'] }
    const shd = encodeSprm(0xc64d, [0, 0, 0, 0xff, 0, 0, 0, 0, 0, 0])
    const bytes = syntheticTableDoc({ rows: [row], cellSprms: [[shd]] })
    const xml = await documentXml((await convertLegacyDocToDocx(bytes)).docx)
    expect(xml).toContain('<w:shd w:val="clear" w:color="auto" w:fill="000000"/>')
  })
})
