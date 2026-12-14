import JSZip from 'jszip'
import { describe, expect, it } from 'vitest'

import {
  applyCellEditsToXlsx,
  assertOnlyTouchedEntriesChanged,
} from '@seuoffice/xlsx-gateway/gateway/xlsx-gateway'
import { relsPathFor, resolveRelTarget } from '@seuoffice/xlsx-gateway/gateway/xlsx-drawing-add'
import {
  SheetEditError,
  tableDisplayName,
  validateSheetName,
  type SheetEditPlan,
} from '@seuoffice/xlsx-gateway/gateway/xlsx-sheets'
import {
  book,
  entriesOf,
  relsPart,
  save,
  worksheet,
  type SavedBook,
} from '../../../packages/xlsx-gateway/tests/helpers/save-harness'
import {
  buildCompatibilityFixture,
  buildSatelliteSheetFixture,
  buildSheetsFixture,
} from './fixture-builder'

async function entryText(buffer: Buffer, path: string): Promise<string> {
  const zip = await JSZip.loadAsync(buffer)
  return zip.file(path)?.async('text') ?? ''
}

const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'

const unescapeXml = (text: string): string =>
  text
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&amp;/g, '&')
const escapeXml = (text: string): string =>
  text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

/// Renames sheet `from` to `to` in a workbook whose sheet `Host` holds
/// `formulas` (one per cell of row 1), and returns those formulas as saved.
async function formulasAfterRename(
  formulas: readonly string[],
  from: string,
  to: string,
): Promise<string[]> {
  const cells = formulas
    .map(
      (formula, index) =>
        `<c r="${String.fromCharCode(65 + index)}1"><f>${escapeXml(formula)}</f></c>`,
    )
    .join('')
  const saved = await save(
    book({
      sheets: [
        { name: from },
        { name: 'Host', xml: worksheet(`<sheetData><row r="1">${cells}</row></sheetData>`) },
      ],
    }),
    {
      sheetPlan: {
        renames: [{ sheetName: from, newName: to }],
        additions: [],
        removals: [],
        order: [to, 'Host'],
      },
    },
  )
  return [...saved.sheet(1).matchAll(/<f>([^<]*)<\/f>/g)].map((match) => unescapeXml(match[1]!))
}

const plan = (fields: Partial<SheetEditPlan> & Pick<SheetEditPlan, 'order'>): SheetEditPlan => ({
  renames: [],
  additions: [],
  removals: [],
  ...fields,
})

describe('sheet name rules', () => {
  it('accepts ordinary names and rejects forbidden shapes', () => {
    expect(() => validateSheetName('Budget 2026')).not.toThrow()
    expect(() => validateSheetName('')).toThrow(SheetEditError)
    expect(() => validateSheetName('x'.repeat(32))).toThrow(SheetEditError)
    expect(() => validateSheetName('a[b')).toThrow(SheetEditError)
    expect(() => validateSheetName('a:b')).toThrow(SheetEditError)
    expect(() => validateSheetName("'edge")).toThrow(SheetEditError)
  })

  it('quotes qualifiers only when Excel requires it', async () => {
    const qualifier = async (name: string) =>
      (await formulasAfterRename(['Src!A1'], 'Src', name))[0]
    expect(await qualifier('Data')).toBe('Data!A1')
    expect(await qualifier('My Sheet')).toBe("'My Sheet'!A1")
    expect(await qualifier('A1')).toBe("'A1'!A1")
    expect(await qualifier('TRUE')).toBe("'TRUE'!A1")
    expect(await qualifier("O'Brien")).toBe("'O''Brien'!A1")
  })
})

describe('renameSheetInFormula', () => {
  it('rewrites qualified references and leaves the rest alone', async () => {
    expect(
      await formulasAfterRename(['Data!A1+SUM(Data!B1:B9)+A1', 'Other!A1'], 'Data', 'Numbers'),
    ).toEqual(['Numbers!A1+SUM(Numbers!B1:B9)+A1', 'Other!A1'])
    expect(await formulasAfterRename(['\'My Sheet\'!$A$1&"Data!A1"'], 'My Sheet', 'Plain')).toEqual(
      ['Plain!$A$1&"Data!A1"'],
    )
  })
})

describe('sheet visibility and order save', () => {
  it('writes state="hidden", reorders tabs, and drops calcChain on reorder', async () => {
    const mutation = await applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
      renames: [],
      additions: [],
      removals: [],
      hiddenChanges: [{ sheetName: 'Other', hidden: true }],
      orderChanged: true,
      order: ['My Sheet', 'Data', 'Other'],
    })
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).toContain('<sheet state="hidden" name="Other"')
    const sheetNames = [...workbook.matchAll(/<sheet[^>]*\bname="([^"]+)"/g)].map((m) => m[1])
    expect(sheetNames).toEqual(['My Sheet', 'Data', 'Other'])
  })

  it('unhides by removing the state attribute and rejects hiding every sheet', async () => {
    const source = await buildSheetsFixture()
    await expect(
      applyCellEditsToXlsx(source, [], [], [], {
        renames: [],
        additions: [],
        removals: [],
        hiddenChanges: [
          { sheetName: 'Data', hidden: true },
          { sheetName: 'Other', hidden: true },
          { sheetName: 'My Sheet', hidden: true },
        ],
        order: ['Data', 'Other', 'My Sheet'],
      }),
    ).rejects.toThrow(/at least one visible sheet/)
  })
})

describe('sheet rename save', () => {
  it('renames in workbook.xml and rewrites formulas, chart series, defined names, and hyperlink anchors', async () => {
    const mutation = await applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
      renames: [{ sheetName: 'Data', newName: 'Numbers' }],
      additions: [],
      removals: [],
      order: ['Numbers', 'Other', 'My Sheet'],
    })
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).toContain('<sheet name="Numbers" sheetId="1" r:id="rId1"/>')
    expect(workbook).toContain('<definedName name="GlobalTotal">Numbers!$A$1</definedName>')
    const other = await entryText(mutation.buffer, 'xl/worksheets/sheet2.xml')
    expect(other).toContain("<f>Numbers!A1+SUM('My Sheet'!A1:A2)</f>")
    expect(other).toContain('location="Numbers!A1"')
    const chart = await entryText(mutation.buffer, 'xl/charts/chart1.xml')
    expect(chart).toContain('<c:f>Numbers!$A$1:$A$2</c:f>')
    // The renamed sheet's own content had no self-references; untouched.
    expect(mutation.touchedEntries).not.toContain('xl/worksheets/sheet1.xml')
  })

  it('quotes the new name when needed and unquotes when not', async () => {
    const mutation = await applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
      renames: [{ sheetName: 'My Sheet', newName: 'Plain' }],
      additions: [],
      removals: [],
      order: ['Data', 'Other', 'Plain'],
    })
    const data = await entryText(mutation.buffer, 'xl/worksheets/sheet1.xml')
    expect(data).toContain('<f>Plain!A1*2</f>')
    const other = await entryText(mutation.buffer, 'xl/worksheets/sheet2.xml')
    expect(other).toContain('<f>Data!A1+SUM(Plain!A1:A2)</f>')
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).toContain(
      '<definedName name="LocalMy" localSheetId="2">Plain!$A$1</definedName>',
    )

    const spaced = await applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
      renames: [{ sheetName: 'Data', newName: 'New Data' }],
      additions: [],
      removals: [],
      order: ['New Data', 'Other', 'My Sheet'],
    })
    const spacedOther = await entryText(spaced.buffer, 'xl/worksheets/sheet2.xml')
    expect(spacedOther).toContain("<f>'New Data'!A1+SUM('My Sheet'!A1:A2)</f>")
  })

  it('rejects duplicate and invalid names', async () => {
    await expect(
      applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
        renames: [{ sheetName: 'Data', newName: 'Other' }],
        additions: [],
        removals: [],
        order: ['Other', 'Other', 'My Sheet'],
      }),
    ).rejects.toThrow('same name')
    await expect(
      applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
        renames: [{ sheetName: 'Data', newName: 'bad[name' }],
        additions: [],
        removals: [],
        order: ['bad[name', 'Other', 'My Sheet'],
      }),
    ).rejects.toThrow('forbidden character')
  })
})

describe('sheet add save', () => {
  it('creates the part with its override, relationship, and tab entry, and accepts cell edits', async () => {
    const mutation = await applyCellEditsToXlsx(
      await buildSheetsFixture(),
      [{ sheetName: 'Extra', row: 0, column: 0, writeValue: true, cell: { value: 'hello' } }],
      [],
      [],
      {
        renames: [],
        additions: [{ name: 'Extra' }],
        removals: [],
        order: ['Data', 'Other', 'My Sheet', 'Extra'],
      },
    )
    expect(mutation.addedEntries).toEqual(['xl/worksheets/sheet4.xml'])
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).toContain('<sheet name="Extra" sheetId="4" r:id="rId6"/>')
    const contentTypes = await entryText(mutation.buffer, '[Content_Types].xml')
    expect(contentTypes).toContain('PartName="/xl/worksheets/sheet4.xml"')
    const rels = await entryText(mutation.buffer, 'xl/_rels/workbook.xml.rels')
    expect(rels).toContain('Id="rId6"')
    expect(rels).toContain('Target="worksheets/sheet4.xml"')
    const added = await entryText(mutation.buffer, 'xl/worksheets/sheet4.xml')
    expect(added).toContain('<is><t xml:space="preserve">hello</t></is>')
    // Adding a sheet shifts tab indexes, so calcChain is dropped for rebuild.
    expect(mutation.removedEntries).toContain('xl/calcChain.xml')
  })
})

describe('sheet remove save', () => {
  it('removes the part, its override and relationship, renumbers scoped names, and fixes the active tab', async () => {
    const mutation = await applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
      renames: [],
      additions: [],
      removals: ['Other'],
      order: ['Data', 'My Sheet'],
    })
    expect(mutation.removedEntries).toEqual(['xl/calcChain.xml', 'xl/worksheets/sheet2.xml'])
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const zip = await JSZip.loadAsync(mutation.buffer)
    expect(zip.file('xl/worksheets/sheet2.xml')).toBeNull()
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).not.toContain('name="Other"')
    // The Print_Area scoped to the removed sheet dies with it; the survivor
    // is renumbered from tab 2 to tab 1, as is the active tab.
    expect(workbook).not.toContain('Print_Area')
    expect(workbook).toContain('<definedName name="LocalMy" localSheetId="1">')
    expect(workbook).toContain('activeTab="1"')
    const contentTypes = await entryText(mutation.buffer, '[Content_Types].xml')
    expect(contentTypes).not.toContain('sheet2.xml')
    const rels = await entryText(mutation.buffer, 'xl/_rels/workbook.xml.rels')
    expect(rels).not.toContain('sheet2.xml')
  })

  it('fails closed when formulas, charts, or defined names still reference the sheet', async () => {
    await expect(
      applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
        renames: [],
        additions: [],
        removals: ['My Sheet'],
        order: ['Data', 'Other'],
      }),
    ).rejects.toThrow('reference "My Sheet"')
    await expect(
      applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
        renames: [],
        additions: [],
        removals: ['Data'],
        order: ['Other', 'My Sheet'],
      }),
    ).rejects.toThrow('"Data"')
  })

  it('refuses to remove the last visible sheet', async () => {
    await expect(
      applyCellEditsToXlsx(await buildCompatibilityFixture(), [], [], [], {
        renames: [],
        additions: [],
        removals: ['Sheet1'],
        order: [],
      }),
    ).rejects.toThrow('visible sheet')
  })

  it('classifies removed-sheet relationships into owned, ignorable, and blocking', async () => {
    /** the sheets fixture with `rels` on "Other" (and the parts they own), saved without "Other" */
    const removeOther = async (rels: string): Promise<SavedBook> => {
      const entries = await entriesOf(await buildSheetsFixture())
      entries.set('xl/worksheets/_rels/sheet2.xml.rels', rels)
      entries.set(
        'xl/drawings/drawing1.xml',
        '<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"/>',
      )
      entries.set(
        'xl/comments1.xml',
        '<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>',
      )
      entries.set('xl/printerSettings/printerSettings1.bin', new Uint8Array([1, 2, 3]))
      entries.set(
        'xl/pivotTables/pivotTable1.xml',
        '<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>',
      )
      entries.set('xl/slicers/slicer1.xml', '<slicers/>')
      return save(entries, {
        sheetPlan: plan({ removals: ['Other'], order: ['Data', 'My Sheet'] }),
      })
    }
    const rels =
      '<Relationships>' +
      '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>' +
      '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments1.xml"/>' +
      '<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/>' +
      '<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/printerSettings" Target="../printerSettings/printerSettings1.bin"/>' +
      '</Relationships>'
    // the drawing and the comments die with the sheet; the hyperlink and the printer settings are not owned parts
    const saved = await removeOther(rels)
    expect([...saved.plan.removedEntries].sort()).toEqual([
      'xl/calcChain.xml',
      'xl/comments1.xml',
      'xl/drawings/drawing1.xml',
      'xl/worksheets/_rels/sheet2.xml.rels',
      'xl/worksheets/sheet2.xml',
    ])
    expect(saved.has('xl/printerSettings/printerSettings1.bin')).toBe(true)
    const pivotRels =
      '<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable" Target="../pivotTables/pivotTable1.xml"/></Relationships>'
    await expect(removeOther(pivotRels)).rejects.toThrow(/pivot table/)
    const slicerRels =
      '<Relationships><Relationship Id="rId1" Type="http://schemas.microsoft.com/office/2007/relationships/slicer" Target="../slicers/slicer1.xml"/></Relationships>'
    await expect(removeOther(slicerRels)).rejects.toThrow(SheetEditError)
  })

  it('rel-path helpers resolve targets and rels locations', async () => {
    expect(resolveRelTarget('xl/worksheets/sheet2.xml', '../drawings/drawing1.xml')).toBe(
      'xl/drawings/drawing1.xml',
    )
    expect(resolveRelTarget('xl/worksheets/sheet2.xml', '../comments1.xml')).toBe(
      'xl/comments1.xml',
    )
    expect(resolveRelTarget('xl/charts/chart1.xml', 'colors1.xml')).toBe('xl/charts/colors1.xml')
    expect(resolveRelTarget('xl/workbook.xml', 'worksheets/sheet%201.xml')).toBe(
      'xl/worksheets/sheet 1.xml',
    )
    expect(resolveRelTarget('xl/worksheets/sheet2.xml', '../media/image%20一.png')).toBe(
      'xl/media/image 一.png',
    )
    expect(() => resolveRelTarget('xl/workbook.xml', 'worksheets/%ZZ.xml')).toThrow()
    expect(() => resolveRelTarget('xl/workbook.xml', '../../outside.xml')).toThrow()
    expect(relsPathFor('xl/drawings/drawing1.xml')).toBe('xl/drawings/_rels/drawing1.xml.rels')
    // A removal keeps a part another .rels still targets, reading each .rels
    // relative to the part it belongs to: xl/drawings/_rels/drawing2.xml.rels
    // is xl/drawings/drawing2.xml's (its ../media target is xl/media), and
    // _rels/.rels is the package root's (its xl/media target is xl/media).
    const shared = await save(
      await entriesOf(await buildSatelliteSheetFixture({ sharedImage: true })),
      {
        sheetPlan: plan({ removals: ['Deco'], order: ['Keep'] }),
      },
    )
    expect(shared.plan.removedEntries).toContain('xl/drawings/drawing1.xml')
    expect(shared.plan.removedEntries).not.toContain('xl/media/image1.png')
    const rooted = await entriesOf(await buildSatelliteSheetFixture())
    const packageRels = rooted.get('_rels/.rels') as string
    rooted.set(
      '_rels/.rels',
      packageRels.replace(
        '</Relationships>',
        `<Relationship Id="rIdThumb" Type="${REL}/image" Target="xl/media/image1.png"/></Relationships>`,
      ),
    )
    const kept = await save(rooted, { sheetPlan: plan({ removals: ['Deco'], order: ['Keep'] }) })
    expect(kept.plan.removedEntries).toContain('xl/drawings/drawing1.xml')
    expect(kept.plan.removedEntries).not.toContain('xl/media/image1.png')
    expect(tableDisplayName('<table id="1" name="T1" displayName="DecoTable" ref="A1:A2"/>')).toBe(
      'DecoTable',
    )
  })

  it('definedNamesUseToken sees surviving names and skips names scoped to removed sheets', async () => {
    /** the satellite workbook holding `definedName`, saved without "Deco" (which owns DecoTable, tab 1) */
    const removeDeco = async (definedName: string): Promise<SavedBook> => {
      const entries = await entriesOf(await buildSatelliteSheetFixture())
      const workbook = entries.get('xl/workbook.xml') as string
      entries.set(
        'xl/workbook.xml',
        workbook.replace('</sheets>', `</sheets><definedNames>${definedName}</definedNames>`),
      )
      return save(entries, { sheetPlan: plan({ removals: ['Deco'], order: ['Keep'] }) })
    }
    const refused = /A workbook defined name uses table "DecoTable"/
    // scoped to the removed sheet: it dies with it
    await expect(
      removeDeco('<definedName name="Scoped" localSheetId="1">SUM(DecoTable[Amt])</definedName>'),
    ).resolves.toBeDefined()
    // the same name scoped to the surviving sheet still reads the table
    await expect(
      removeDeco('<definedName name="Scoped" localSheetId="0">SUM(DecoTable[Amt])</definedName>'),
    ).rejects.toThrow(refused)
    await expect(
      removeDeco('<definedName name="Global">SUM(DecoTable[Amt])</definedName>'),
    ).rejects.toThrow(refused)
    await expect(
      removeDeco('<definedName name="Global">SUM(OtherTable[Amt])</definedName>'),
    ).resolves.toBeDefined()
    // table names are case-insensitive in Excel
    await expect(
      removeDeco('<definedName name="Global">SUM(decotable[Amt])</definedName>'),
    ).rejects.toThrow(refused)
  })

  it('pivotCacheReadsFromSheet matches the worksheetSource sheet case-insensitively', async () => {
    const readsPL =
      '<pivotCacheDefinition><cacheSource type="worksheet">' +
      '<worksheetSource ref="A1:B9" sheet="P&amp;L Data"/>' +
      '</cacheSource></pivotCacheDefinition>'
    /** a workbook of Keep, `target` and Other with the pivot cache `cache`, saved without `removed` */
    const remove = (target: string, removed: string, cache: string) =>
      save(
        book({
          sheets: [{ name: 'Keep' }, { name: target }, { name: 'Other' }],
          parts: { 'xl/pivotCache/pivotCacheDefinition1.xml': cache },
        }),
        {
          sheetPlan: plan({
            removals: [removed],
            order: ['Keep', target, 'Other'].filter((name) => name !== removed),
          }),
        },
      )
    const refused = /A pivot table reads its source data from/
    await expect(remove('P&L Data', 'P&L Data', readsPL)).rejects.toThrow(refused)
    await expect(remove('p&l data', 'p&l data', readsPL)).rejects.toThrow(refused)
    await expect(remove('P&L Data', 'Other', readsPL)).resolves.toBeDefined()
    await expect(remove('P&L Data', 'P&L Data', '<pivotCacheDefinition/>')).resolves.toBeDefined()
  })

  it('renameSheetInPivotCacheSource rewrites only matching sources and encodes the new name', async () => {
    const cache =
      '<pivotCacheDefinition><cacheSource type="worksheet">' +
      '<worksheetSource ref="A1:B9" sheet="Data"/>' +
      '</cacheSource></pivotCacheDefinition>'
    const rename = (from: string, to: string) =>
      save(
        book({
          sheets: [{ name: 'Data' }, { name: 'Other' }],
          parts: { 'xl/pivotCache/pivotCacheDefinition1.xml': cache },
        }),
        {
          sheetPlan: plan({
            renames: [{ sheetName: from, newName: to }],
            order: ['Data', 'Other'].map((name) => (name === from ? to : name)),
          }),
        },
      )
    expect(
      (await rename('Data', 'P&L Data')).text('xl/pivotCache/pivotCacheDefinition1.xml'),
    ).toContain('sheet="P&amp;L Data"')
    expect((await rename('Other', 'X')).text('xl/pivotCache/pivotCacheDefinition1.xml')).toBe(cache)
  })

  it('cascade-removes the drawings, charts, images, comments, VML, and tables the sheet owns', async () => {
    const mutation = await applyCellEditsToXlsx(await buildSatelliteSheetFixture(), [], [], [], {
      renames: [],
      additions: [],
      removals: ['Deco'],
      order: ['Keep'],
    })
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    expect([...mutation.removedEntries].sort()).toEqual([
      'xl/charts/_rels/chart1.xml.rels',
      'xl/charts/chart1.xml',
      'xl/charts/colors1.xml',
      'xl/comments1.xml',
      'xl/drawings/_rels/drawing1.xml.rels',
      'xl/drawings/drawing1.xml',
      'xl/drawings/vmlDrawing1.vml',
      'xl/media/image1.png',
      'xl/tables/table1.xml',
      'xl/worksheets/_rels/sheet2.xml.rels',
      'xl/worksheets/sheet2.xml',
    ])
    const contentTypes = await entryText(mutation.buffer, '[Content_Types].xml')
    for (const gone of [
      'sheet2.xml',
      'drawing1.xml',
      'chart1.xml',
      'colors1.xml',
      'comments1.xml',
      'table1.xml',
    ]) {
      expect(contentTypes).not.toContain(gone)
    }
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).not.toContain('name="Deco"')
  })

  it('keeps an image a surviving sheet still references', async () => {
    const mutation = await applyCellEditsToXlsx(
      await buildSatelliteSheetFixture({ sharedImage: true }),
      [],
      [],
      [],
      { renames: [], additions: [], removals: ['Deco'], order: ['Keep'] },
    )
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    expect(mutation.removedEntries).not.toContain('xl/media/image1.png')
    expect(mutation.removedEntries).toContain('xl/drawings/drawing1.xml')
    const zip = await JSZip.loadAsync(mutation.buffer)
    expect(zip.file('xl/media/image1.png')).not.toBeNull()
    expect(zip.file('xl/drawings/drawing2.xml')).not.toBeNull()
  })

  it('renames another sheet in the same save as the cascade removal', async () => {
    // The rename pass rewrites chart references; charts dying with the
    // removed sheet are already gone from the package and must be skipped.
    const mutation = await applyCellEditsToXlsx(await buildSatelliteSheetFixture(), [], [], [], {
      renames: [{ sheetName: 'Keep', newName: 'Kept' }],
      additions: [],
      removals: ['Deco'],
      order: ['Kept'],
    })
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).toContain('name="Kept"')
    expect(workbook).not.toContain('name="Deco"')
    expect(mutation.removedEntries).toContain('xl/charts/chart1.xml')
  })

  it('ignores a structured reference in a defined name scoped to the removed sheet', async () => {
    const mutation = await applyCellEditsToXlsx(
      await buildSatelliteSheetFixture({ scopedTableName: true }),
      [],
      [],
      [],
      { renames: [], additions: [], removals: ['Deco'], order: ['Keep'] },
    )
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    // The scoped name dies with the sheet.
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).not.toContain('DecoRef')
  })

  it('fails closed on pivot tables and on surviving structured references into the table', async () => {
    await expect(
      applyCellEditsToXlsx(await buildSatelliteSheetFixture({ pivot: true }), [], [], [], {
        renames: [],
        additions: [],
        removals: ['Deco'],
        order: ['Keep'],
      }),
    ).rejects.toThrow(/pivot table/)
    await expect(
      applyCellEditsToXlsx(await buildSatelliteSheetFixture({ tableRef: true }), [], [], [], {
        renames: [],
        additions: [],
        removals: ['Deco'],
        order: ['Keep'],
      }),
    ).rejects.toThrow(/table "DecoTable"/)
  })

  it('fails closed on a differently-cased structured reference into the table', async () => {
    await expect(
      applyCellEditsToXlsx(await buildSatelliteSheetFixture({ tableRefLower: true }), [], [], [], {
        renames: [],
        additions: [],
        removals: ['Deco'],
        order: ['Keep'],
      }),
    ).rejects.toThrow(/table "DecoTable"/)
  })

  it('fails closed when a pivot cache reads its source rows from the removed sheet', async () => {
    await expect(
      applyCellEditsToXlsx(
        await buildSatelliteSheetFixture({ pivotSourceCache: true }),
        [],
        [],
        [],
        { renames: [], additions: [], removals: ['Deco'], order: ['Keep'] },
      ),
    ).rejects.toThrow(/source data/)
  })

  it('rewrites a pivot cache worksheetSource when its source sheet is renamed', async () => {
    const mutation = await applyCellEditsToXlsx(
      await buildSatelliteSheetFixture({ pivotSourceCache: true }),
      [],
      [],
      [],
      {
        renames: [{ sheetName: 'Deco', newName: 'Deco 2' }],
        additions: [],
        removals: [],
        order: ['Keep', 'Deco 2'],
      },
    )
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const cache = await entryText(mutation.buffer, 'xl/pivotCache/pivotCacheDefinition1.xml')
    expect(cache).toContain('sheet="Deco 2"')
    expect(cache).not.toContain('sheet="Deco"')
  })
})

describe('sheet duplicate save', () => {
  it('copies an Excel-filtered sheet with its criteria and filtered rows intact', async () => {
    const zip = await JSZip.loadAsync(await buildSheetsFixture())
    const workbook = await zip.file('xl/workbook.xml')!.async('text')
    const filterName =
      '<definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">Data!$A$1:$B$3</definedName>'
    zip.file('xl/workbook.xml', workbook.replace('</definedNames>', filterName + '</definedNames>'))
    const worksheet =
      '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' +
      '<sheetPr><tabColor rgb="FF445566"/></sheetPr>' +
      '<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" state="frozen"/></sheetView></sheetViews>' +
      '<cols><col min="1" max="1" width="17" customWidth="1"/></cols>' +
      '<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Score</t></is></c></row>' +
      '<row r="2" ht="32" customHeight="1"><c r="A2" s="1"><v>5</v></c><c r="B2"><f>A2*2</f><v>10</v></c></row>' +
      '<row r="3" hidden="1"><c r="A3"><v>2</v></c></row></sheetData>' +
      '<autoFilter ref="A1:B3"><filterColumn colId="0"><filters><filter val="5"/></filters></filterColumn></autoFilter>' +
      '<mergeCells count="1"><mergeCell ref="C2:D2"/></mergeCells>' +
      '<conditionalFormatting sqref="A2:A3"><cfRule type="expression" priority="1"><formula>A2&gt;4</formula></cfRule></conditionalFormatting>' +
      '<dataValidations count="1"><dataValidation type="whole" sqref="A2:A3"><formula1>0</formula1><formula2>10</formula2></dataValidation></dataValidations></worksheet>'
    zip.file('xl/worksheets/sheet1.xml', worksheet)
    const mutation = await applyCellEditsToXlsx(
      await zip.generateAsync({ type: 'nodebuffer' }),
      [],
      [],
      [],
      {
        renames: [],
        additions: [{ name: 'Data (2)', sourceSheetName: 'Data' }],
        removals: [],
        order: ['Data (2)', 'Data', 'Other', 'My Sheet'],
      },
    )
    assertOnlyTouchedEntriesChanged(mutation)
    expect(await entryText(mutation.buffer, 'xl/worksheets/sheet1.xml')).toBe(worksheet)
    expect(await entryText(mutation.buffer, 'xl/worksheets/sheet4.xml')).toBe(worksheet)
    expect(await entryText(mutation.buffer, 'xl/workbook.xml')).toContain(
      filterName.replace('localSheetId="0"', 'localSheetId="1"'),
    )
  })

  it('seeds the new part from the source and applies edits on top', async () => {
    const mutation = await applyCellEditsToXlsx(
      await buildSheetsFixture(),
      [{ sheetName: 'Data Copy', row: 0, column: 1, writeValue: true, cell: { value: 'copied' } }],
      [],
      [],
      {
        renames: [],
        additions: [{ name: 'Data Copy', sourceSheetName: 'Data' }],
        removals: [],
        order: ['Data', 'Data Copy', 'Other', 'My Sheet'],
      },
    )
    expect(mutation.addedEntries).toEqual(['xl/worksheets/sheet4.xml'])
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    expect(workbook).toContain('<sheet name="Data Copy" sheetId="4" r:id="rId6"/>')
    const copy = await entryText(mutation.buffer, 'xl/worksheets/sheet4.xml')
    // Source content survives — including its formula — plus the new edit.
    expect(copy).toContain("<f>'My Sheet'!A1*2</f>")
    expect(copy).toContain(
      '<c r="B1" t="inlineStr"><is><t xml:space="preserve">copied</t></is></c>',
    )
    // The source part itself is byte-untouched.
    expect(mutation.touchedEntries).not.toContain('xl/worksheets/sheet1.xml')
    const source = await entryText(mutation.buffer, 'xl/worksheets/sheet1.xml')
    expect(source).not.toContain('copied')
    expect(mutation.removedEntries).toContain('xl/calcChain.xml')
  })

  it('clones hyperlink relationships and drops printer settings', async () => {
    const zip = await JSZip.loadAsync(await buildSheetsFixture())
    const sheet1 = await zip.file('xl/worksheets/sheet1.xml')!.async('text')
    zip.file(
      'xl/worksheets/sheet1.xml',
      sheet1.replace(
        '</worksheet>',
        '<pageSetup orientation="landscape" r:id="rId2"/></worksheet>',
      ),
    )
    zip.file(
      'xl/worksheets/_rels/sheet1.xml.rels',
      '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/>' +
        '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/printerSettings" Target="../printerSettings/printerSettings1.bin"/>' +
        '</Relationships>',
    )
    zip.file('xl/printerSettings/printerSettings1.bin', Buffer.from([1, 2, 3]))
    const source = await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' })
    const mutation = await applyCellEditsToXlsx(source, [], [], [], {
      renames: [],
      additions: [{ name: 'Data Copy', sourceSheetName: 'Data' }],
      removals: [],
      order: ['Data', 'Data Copy', 'Other', 'My Sheet'],
    })
    expect(mutation.addedEntries).toEqual([
      'xl/worksheets/_rels/sheet4.xml.rels',
      'xl/worksheets/sheet4.xml',
    ])
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const clonedRels = await entryText(mutation.buffer, 'xl/worksheets/_rels/sheet4.xml.rels')
    expect(clonedRels).toContain('Target="https://example.com"')
    expect(clonedRels).not.toContain('printerSettings')
    const copy = await entryText(mutation.buffer, 'xl/worksheets/sheet4.xml')
    expect(copy).toContain('<pageSetup orientation="landscape"/>')
    expect(copy).not.toContain('r:id="rId2"')
  })

  it('fails closed on drawings, tables, and sheet-scoped defined names', async () => {
    const zip = await JSZip.loadAsync(await buildSheetsFixture())
    zip.file(
      'xl/worksheets/_rels/sheet1.xml.rels',
      '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>' +
        '</Relationships>',
    )
    const withDrawing = await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' })
    await expect(
      applyCellEditsToXlsx(withDrawing, [], [], [], {
        renames: [],
        additions: [{ name: 'Data Copy', sourceSheetName: 'Data' }],
        removals: [],
        order: ['Data', 'Data Copy', 'Other', 'My Sheet'],
      }),
    ).rejects.toThrow('not supported yet')

    // "Other" carries a sheet-scoped Print_Area (localSheetId=1).
    await expect(
      applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
        renames: [],
        additions: [{ name: 'Other Copy', sourceSheetName: 'Other' }],
        removals: [],
        order: ['Data', 'Other', 'Other Copy', 'My Sheet'],
      }),
    ).rejects.toThrow('sheet-scoped defined names')
  })

  it('clone helpers sanitize part-scoped state', async () => {
    /** the sheets fixture with "Data" spelled `sheet` (and `rels`), saved with a copy of it */
    const cloneData = async (sheet: string, rels?: string): Promise<SavedBook> => {
      const entries = await entriesOf(await buildSheetsFixture())
      entries.set('xl/worksheets/sheet1.xml', sheet)
      if (rels !== undefined) entries.set('xl/worksheets/_rels/sheet1.xml.rels', rels)
      entries.set('xl/printerSettings/printerSettings1.bin', new Uint8Array([1, 2, 3]))
      entries.set(
        'xl/comments1.xml',
        '<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>',
      )
      return save(entries, {
        sheetPlan: plan({
          additions: [{ name: 'Data Copy', sourceSheetName: 'Data' }],
          order: ['Data', 'Data Copy', 'Other', 'My Sheet'],
        }),
      })
    }
    const NS = `xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="${REL}"`
    const selected = await cloneData(
      `<worksheet ${NS}><sheetViews><sheetView tabSelected="1" workbookViewId="0"/></sheetViews><sheetData/></worksheet>`,
    )
    expect(selected.text('xl/worksheets/sheet4.xml')).toContain(
      '<sheetViews><sheetView workbookViewId="0"/></sheetViews>',
    )
    const printerRels = relsPart(
      `<Relationship Id="rId3" Type="${REL}/printerSettings" Target="../printerSettings/printerSettings1.bin"/>`,
    )
    const printed = await cloneData(
      `<worksheet ${NS}><sheetData/><pageSetup paperSize="9" r:id="rId3" orientation="portrait"/></worksheet>`,
      printerRels,
    )
    expect(printed.text('xl/worksheets/sheet4.xml')).toContain(
      '<pageSetup paperSize="9" orientation="portrait"/>',
    )
    const hyperlinkOnly =
      '<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/></Relationships>'
    const linked = await cloneData(`<worksheet ${NS}><sheetData/></worksheet>`, hyperlinkOnly)
    expect(linked.text('xl/worksheets/_rels/sheet4.xml.rels')).toBe(hyperlinkOnly)
    const printerOnly =
      '<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/printerSettings" Target="../printerSettings/printerSettings1.bin"/></Relationships>'
    const unprinted = await cloneData(
      `<worksheet ${NS}><sheetData/><pageSetup orientation="landscape" r:id="rId1"/></worksheet>`,
      printerOnly,
    )
    expect(unprinted.has('xl/worksheets/_rels/sheet4.xml.rels')).toBe(false)
    expect(unprinted.text('xl/worksheets/sheet4.xml')).toContain(
      '<pageSetup orientation="landscape"/>',
    )
    const commentRels =
      '<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments1.xml"/></Relationships>'
    await expect(
      cloneData(`<worksheet ${NS}><sheetData/></worksheet>`, commentRels),
    ).rejects.toThrow(SheetEditError)
  })
})

describe('combined sheet operations', () => {
  it('applies add + rename + remove with a reordered tab list in one save', async () => {
    const mutation = await applyCellEditsToXlsx(
      await buildSheetsFixture(),
      [{ sheetName: 'Summary', row: 0, column: 1, writeValue: true, cell: { value: 42 } }],
      [],
      [],
      {
        renames: [{ sheetName: 'Data', newName: 'Numbers' }],
        additions: [{ name: 'Summary' }],
        removals: ['Other'],
        order: ['Summary', 'Numbers', 'My Sheet'],
      },
    )
    expect(() => assertOnlyTouchedEntriesChanged(mutation)).not.toThrow()
    const workbook = await entryText(mutation.buffer, 'xl/workbook.xml')
    const sheetsBlock = /<sheets>([\s\S]*?)<\/sheets>/.exec(workbook)?.[1] ?? ''
    expect(sheetsBlock).toBe(
      '<sheet name="Summary" sheetId="4" r:id="rId6"/>' +
        '<sheet name="Numbers" sheetId="1" r:id="rId1"/>' +
        '<sheet name="My Sheet" sheetId="3" r:id="rId3"/>',
    )
    const chart = await entryText(mutation.buffer, 'xl/charts/chart1.xml')
    expect(chart).toContain('<c:f>Numbers!$A$1:$A$2</c:f>')
    const summary = await entryText(mutation.buffer, 'xl/worksheets/sheet4.xml')
    expect(summary).toContain('<c r="B1"><v>42</v></c>')
  })

  it('rejects an order that does not match the final sheet set', async () => {
    await expect(
      applyCellEditsToXlsx(await buildSheetsFixture(), [], [], [], {
        renames: [],
        additions: [],
        removals: ['Other'],
        order: ['Data', 'Other', 'My Sheet'],
      }),
    ).rejects.toThrow('sheet order')
  })
})
