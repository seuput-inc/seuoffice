import JSZip from 'jszip'
import { describe, expect, it } from 'vitest'

import { applyCellEditsToXlsx } from '../src/gateway/xlsx-gateway'
import type { StructuralOp } from '../src/gateway/xlsx-structure'

/**
 * Drawings and tables reached from a worksheet's relationships shift with its
 * rows. A reference that reaches nothing (no rels part, or no relationship
 * for the id) has nothing to shift: the save goes on and leaves it as it is.
 */

const SHEET_PATH = 'xl/worksheets/sheet1.xml'
const SHEET_RELS_PATH = 'xl/worksheets/_rels/sheet1.xml.rels'
const DRAWING_PATH = 'xl/drawings/drawing1.xml'
const TABLE_PATH = 'xl/tables/table1.xml'
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'

const DRAWING =
  '<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">' +
  '<xdr:twoCellAnchor><xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>2</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>' +
  '<xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>6</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>' +
  '<xdr:sp/><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>'
const TABLE =
  '<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="T" displayName="T" ref="A3:B5">' +
  '<autoFilter ref="A3:B5"/><tableColumns count="2"><tableColumn id="1" name="A"/><tableColumn id="2" name="B"/></tableColumns></table>'

function sheetXml(quote: '"' | "'", prefix = 'r'): string {
  const q = quote
  return (
    `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:${prefix}="${REL}">` +
    '<sheetData><row r="3"><c r="A3" t="inlineStr"><is><t>A</t></is></c><c r="B3" t="inlineStr"><is><t>B</t></is></c></row>' +
    '<row r="4"><c r="A4"><v>7</v></c></row></sheetData>' +
    `<drawing ${prefix}:id=${q}rId1${q}/><tableParts count="1"><tablePart ${prefix}:id=${q}rId2${q}/></tableParts></worksheet>`
  )
}

function relationship(id: string, type: string, target: string, quote: '"' | "'"): string {
  const q = quote
  // Target before Id, as some producers write it.
  return `<Relationship Target=${q}${target}${q} Type=${q}${REL}/${type}${q} Id=${q}${id}${q}/>`
}

function rels(quote: '"' | "'", ids: readonly ('rId1' | 'rId2')[] = ['rId1', 'rId2']): string {
  return (
    '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
    (ids.includes('rId1')
      ? relationship('rId1', 'drawing', '../drawings/drawing1.xml', quote)
      : '') +
    (ids.includes('rId2') ? relationship('rId2', 'table', '../tables/table1.xml', quote) : '') +
    '</Relationships>'
  )
}

async function workbook(
  sheet: string,
  sheetRels: string | null,
  drawingPath = DRAWING_PATH,
): Promise<Buffer> {
  const zip = new JSZip()
  zip.file(
    '[Content_Types].xml',
    '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' +
      '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' +
      '<Default Extension="xml" ContentType="application/xml"/>' +
      '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>' +
      '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' +
      '<Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>' +
      '<Override PartName="/xl/tables/table1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"/>' +
      '</Types>',
  )
  zip.file(
    '_rels/.rels',
    '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
      `<Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`,
  )
  zip.file(
    'xl/workbook.xml',
    `<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="${REL}">` +
      '<sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>',
  )
  zip.file(
    'xl/_rels/workbook.xml.rels',
    '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
      `<Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`,
  )
  zip.file(SHEET_PATH, sheet)
  if (sheetRels !== null) zip.file(SHEET_RELS_PATH, sheetRels)
  zip.file(drawingPath, DRAWING)
  zip.file(TABLE_PATH, TABLE)
  return zip.generateAsync({ type: 'nodebuffer' })
}

async function save(
  source: Buffer,
  ops: readonly StructuralOp[],
): Promise<{ sheet: string; drawing: string; table: string }> {
  const mutation = await applyCellEditsToXlsx(source, [], [{ sheetName: 'Data', ops }])
  const zip = await JSZip.loadAsync(mutation.buffer)
  const text = (path: string) => zip.file(path)!.async('text')
  return {
    sheet: await text(SHEET_PATH),
    drawing: await text(DRAWING_PATH),
    table: await text(TABLE_PATH),
  }
}

const INSERT: StructuralOp[] = [{ kind: 'insert-rows', index: 1, count: 2 }]
const REMOVE: StructuralOp[] = [{ kind: 'remove-rows', index: 0, count: 1 }]

describe('rows shift the drawings and tables a worksheet anchors', () => {
  it('moves drawing anchors and table ranges on an insert', async () => {
    const saved = await save(await workbook(sheetXml('"'), rels('"')), INSERT)
    expect(saved.sheet).toContain('<row r="6"><c r="A6"><v>7</v></c></row>')
    expect(saved.drawing).toContain('<xdr:row>4</xdr:row>')
    expect(saved.drawing).toContain('<xdr:row>8</xdr:row>')
    expect(saved.table).toContain('ref="A5:B7"')
  })

  it('moves drawing anchors and table ranges on a removal', async () => {
    const saved = await save(await workbook(sheetXml('"'), rels('"')), REMOVE)
    expect(saved.sheet).toContain('<row r="3"><c r="A3"><v>7</v></c></row>')
    expect(saved.drawing).toContain('<xdr:row>1</xdr:row>')
    expect(saved.drawing).toContain('<xdr:row>5</xdr:row>')
    expect(saved.table).toContain('ref="A2:B4"')
  })

  it('reads ids and targets written with single quotes', async () => {
    const saved = await save(await workbook(sheetXml("'"), rels("'")), INSERT)
    expect(saved.drawing).toContain('<xdr:row>4</xdr:row>')
    expect(saved.table).toContain('ref="A5:B7"')
  })

  it('reads ids under a prefix other than r bound to the relationships namespace', async () => {
    const saved = await save(await workbook(sheetXml('"', 'rel'), rels('"')), INSERT)
    expect(saved.drawing).toContain('<xdr:row>4</xdr:row>')
    expect(saved.table).toContain('ref="A5:B7"')
  })

  it('saves a sheet whose relationships part is missing and leaves its references alone', async () => {
    for (const ops of [INSERT, REMOVE]) {
      const saved = await save(await workbook(sheetXml('"'), null), ops)
      expect(saved.sheet).toContain('<drawing r:id="rId1"/>')
      expect(saved.sheet).toContain('<tablePart r:id="rId2"/>')
      expect(saved.sheet).not.toContain('<row r="4"><c r="A4"><v>7</v>')
      expect(saved.drawing).toBe(DRAWING)
      expect(saved.table).toBe(TABLE)
    }
  })

  it('skips only the part whose relationship id is dangling', async () => {
    const saved = await save(await workbook(sheetXml('"'), rels('"', ['rId2'])), INSERT)
    expect(saved.sheet).toContain('<row r="6"><c r="A6"><v>7</v></c></row>')
    expect(saved.sheet).toContain('<drawing r:id="rId1"/>')
    expect(saved.drawing).toBe(DRAWING)
    expect(saved.table).toContain('ref="A5:B7"')
  })

  it('reads relationship prefixes bound on the elements that use them', async () => {
    const sheet =
      '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' +
      '<sheetData><row r="4"><c r="A4"><v>7</v></c></row></sheetData>' +
      `<drawing xmlns:d="${REL}" d:id="rId1"/>` +
      `<tableParts count="1" xmlns:q="${REL}"><tablePart q:id="rId2"/></tableParts></worksheet>`
    const saved = await save(await workbook(sheet, rels('"')), INSERT)
    expect(saved.sheet).toContain('<row r="6"><c r="A6"><v>7</v></c></row>')
    expect(saved.drawing).toContain('<xdr:row>4</xdr:row>')
    expect(saved.table).toContain('ref="A5:B7"')
  })

  it('follows a prefix rebound on an inner element', async () => {
    // r is the relationships prefix at the root but not under tableParts
    const sheet =
      `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="${REL}">` +
      '<sheetData><row r="4"><c r="A4"><v>7</v></c></row></sheetData><drawing r:id="rId1"/>' +
      `<tableParts count="1" xmlns:r="urn:example:other" xmlns:q="${REL}">` +
      '<tablePart r:id="rId1" q:id="rId2"/></tableParts></worksheet>'
    const saved = await save(await workbook(sheet, rels('"')), INSERT)
    expect(saved.drawing).toContain('<xdr:row>4</xdr:row>')
    expect(saved.table).toContain('ref="A5:B7"')
  })

  it('refuses to save when the sheet relationships part is not well-formed', async () => {
    const whole = rels('"')
    for (const broken of [
      whole.slice(0, whole.indexOf('../tables/') + 5),
      whole.replace('</Relationships>', ''),
      whole.replace('/>', '>'),
      // the same attribute twice
      whole.replace(
        'Target="../drawings/drawing1.xml"',
        'Target="../drawings/drawing1.xml" Target="x.xml"',
      ),
      // an entity XML does not define
      whole.replace('../drawings/drawing1.xml', '../drawings/drawing&bogus;1.xml'),
      // a relationship without its target, or without its id
      whole.replace('Target="../drawings/drawing1.xml" ', ''),
      whole.replace(' Id="rId2"', ''),
      // the same breakage on elements the read does not collect
      whole.replace('<Relationships ', '<Relationships dup="1" dup="2" '),
      whole.replace('</Relationships>', '<Other a="&bogus;"/></Relationships>'),
      whole.replace('</Relationships>', '<Other a="<"/></Relationships>'),
      whole.replace('</Relationships>', '<Other a=1/></Relationships>'),
    ]) {
      await expect(save(await workbook(sheetXml('"'), broken), INSERT)).rejects.toThrow(
        SHEET_RELS_PATH,
      )
    }
  })

  it('refuses to save when a relationship target is not a package path', async () => {
    for (const target of [
      '../../../outside.xml',
      '%zz',
      'https://example.com/drawing.xml',
      'C:/drawings/drawing1.xml',
      '..\\drawings\\drawing1.xml',
      '../drawings//drawing1.xml',
      '../drawings/drawing1.xml/',
      '../drawings/drawing1.xml.',
      '..%2Fdrawings%2Fdrawing1.xml',
      '../drawings/drawing1.xml#part',
      // a directory, not a part
      '../drawings/drawing1.xml/.',
      '../drawings/drawing1.xml/..',
    ]) {
      const broken = rels('"').replace('../drawings/drawing1.xml', target)
      await expect(save(await workbook(sheetXml('"'), broken), INSERT)).rejects.toThrow(
        'Invalid OPC relationship target',
      )
    }
  })

  it('finds a percent-encoded part name under its encoded entry', async () => {
    const encoded = rels('"').replace('../drawings/drawing1.xml', '../drawings/a%20b.xml')
    const source = await workbook(sheetXml('"'), encoded, 'xl/drawings/a%20b.xml')
    const mutation = await applyCellEditsToXlsx(source, [], [{ sheetName: 'Data', ops: INSERT }])
    const zip = await JSZip.loadAsync(mutation.buffer)
    expect(await zip.file('xl/drawings/a%20b.xml')!.async('text')).toContain('<xdr:row>4</xdr:row>')
  })

  it('still finds a percent-encoded part name stored decoded', async () => {
    const encoded = rels('"').replace('../drawings/drawing1.xml', '../drawings/a%20b.xml')
    const source = await workbook(sheetXml('"'), encoded, 'xl/drawings/a b.xml')
    const mutation = await applyCellEditsToXlsx(source, [], [{ sheetName: 'Data', ops: INSERT }])
    const zip = await JSZip.loadAsync(mutation.buffer)
    expect(await zip.file('xl/drawings/a b.xml')!.async('text')).toContain('<xdr:row>4</xdr:row>')
  })
})
