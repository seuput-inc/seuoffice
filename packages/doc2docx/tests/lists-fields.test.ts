import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import JSZip from 'jszip'
import { describe, expect, it } from 'vitest'
import { parseDocx } from '@seuoffice/docx-engine'
import { convertLegacyDocToDocx } from '../src/index'
import {
  SYNTHETIC_TEXT_OFFSET,
  buildSyntheticDoc,
  encodeChpxFkp,
  encodeListParagraphPapx,
  encodePapxFkp,
  encodeSprm,
  type SyntheticLevelOverride,
  type SyntheticListDefinition,
  type SyntheticPapxEntry,
} from './helpers/synthetic-doc'

function fixtureBytes(name: string): Uint8Array {
  return new Uint8Array(readFileSync(fileURLToPath(new URL('./fixtures/' + name, import.meta.url))))
}

async function zipText(docx: Uint8Array, path: string): Promise<string | undefined> {
  const zip = await JSZip.loadAsync(docx)
  const file = zip.file(path)
  return file ? file.async('string') : undefined
}

/** build a .doc whose body text marks list paragraphs via their PAPX sprms */
function syntheticListDoc(options: {
  text: string
  paragraphs: Array<{ startCp: number; ilfo: number; ilvl?: number }>
  lists: SyntheticListDefinition[]
  listOverrides?: number[]
  listLevelOverrides?: Array<SyntheticLevelOverride[] | undefined>
  fonts?: string[]
}): Uint8Array {
  const entries: SyntheticPapxEntry[] = options.paragraphs.map((paragraph) => ({
    fcStart: SYNTHETIC_TEXT_OFFSET + paragraph.startCp * 2,
    fcEnd: 0,
    istd: 0,
    grpprl: encodeListParagraphPapx(paragraph.ilfo, paragraph.ilvl ?? 0),
  }))
  entries.sort((left, right) => left.fcStart - right.fcStart)
  entries.forEach((entry, index) => {
    entry.fcEnd =
      index + 1 < entries.length
        ? entries[index + 1]!.fcStart
        : SYNTHETIC_TEXT_OFFSET + options.text.length * 2
  })
  return buildSyntheticDoc({
    pieces: [{ text: options.text }],
    papxFkpPages: [encodePapxFkp(entries)],
    lists: options.lists,
    ...(options.listOverrides ? { listOverrides: options.listOverrides } : {}),
    ...(options.listLevelOverrides ? { listLevelOverrides: options.listLevelOverrides } : {}),
    ...(options.fonts ? { fonts: options.fonts } : {}),
  })
}

describe('lists-link.doc: numbering + hyperlink reconstruction', () => {
  const bytes = fixtureBytes('lists-link.doc')

  it('writes numPr, numbering definitions and an external hyperlink', async () => {
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    expect(warnings).toEqual([])
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect((xml.match(/<w:numPr>/g) ?? []).length).toBe(3)
    expect(xml).toContain('<w:numId w:val="101"/>')
    expect(xml).toContain('<w:numId w:val="104"/>')
    expect(xml).toContain('<w:hyperlink r:id=')
    expect(xml).toContain('the site')
    expect(xml).not.toContain('HYPERLINK')
    const rels = (await zipText(docx, 'word/_rels/document.xml.rels'))!
    expect(rels).toMatch(
      /Type="[^"]+\/hyperlink" Target="https:\/\/example\.org\/" TargetMode="External"/,
    )
    const numbering = (await zipText(docx, 'word/numbering.xml'))!
    expect(numbering).toContain('<w:abstractNum w:abstractNumId="10">')
    expect(numbering).toContain('<w:abstractNum w:abstractNumId="11">')
    expect(numbering).toContain('<w:numFmt w:val="bullet"/>')
    // the Symbol-font bullet keeps its private-use code with the level's rFonts
    expect(numbering).toContain(
      '<w:lvlText w:val="&#xF0B7;"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="360" w:hanging="360"/></w:pPr><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol" w:hint="default"/></w:rPr>',
    )
    expect(numbering).toContain('<w:lvlText w:val="%1."/>')
    expect(numbering).toContain('<w:num w:numId="101">')
    expect(numbering).toContain('<w:num w:numId="104">')
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })
})

describe('rich.doc: lists + hyperlink alongside table and image', () => {
  it('keeps the stage 3c-2/3c-3 content and reconstructs stage 3c-4', async () => {
    const bytes = fixtureBytes('rich.doc')
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('<w:tbl>')
    expect(xml).toContain('<w:drawing>')
    expect(xml).toContain('<w:hyperlink r:id=')
    expect(xml).toContain('<w:numId w:val="101"/>')
    expect(warnings.some((warning) => warning.includes('lists are not converted'))).toBe(false)
    expect(warnings.some((warning) => warning.includes('hyperlinks are not converted'))).toBe(false)
    const rels = (await zipText(docx, 'word/_rels/document.xml.rels'))!
    expect(rels).toContain('Target="https://example.com/doc" TargetMode="External"')
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })
})

describe('synthetic list tables', () => {
  it('applies LFOLVL overrides: a restart value and a replacement bullet level', async () => {
    const bytes = syntheticListDoc({
      text: 'One\rTwo\r',
      paragraphs: [
        { startCp: 0, ilfo: 1 },
        { startCp: 4, ilfo: 2 },
      ],
      lists: [
        { lsid: 7, simple: true, levels: [{ numberFormat: 0, levelText: '\u0000.' }] },
        { lsid: 8, simple: true, levels: [{ numberFormat: 0, levelText: '*' }] },
      ],
      listLevelOverrides: [
        [{ ilvl: 0, startAt: 5 }],
        [{ ilvl: 0, level: { numberFormat: 23, levelText: '\uf0b7', indentLeft: 360 } }],
      ],
    })
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    expect(warnings).toEqual([])
    const numbering = (await zipText(docx, 'word/numbering.xml'))!
    expect(numbering).toContain(
      '<w:num w:numId="101"><w:abstractNumId w:val="10"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>',
    )
    expect(numbering).toMatch(
      /<w:num w:numId="102"><w:abstractNumId w:val="11"\/><w:lvlOverride w:ilvl="0"><w:lvl w:ilvl="0"><w:start w:val="1"\/><w:numFmt w:val="bullet"\/>.*<w:lvlText w:val="\u2022"\/>.*<\/w:lvlOverride><\/w:num>/,
    )
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })

  it('writes the reconstructed levels (numFmt, start, indents) into numbering.xml', async () => {
    const bytes = syntheticListDoc({
      text: 'One\r',
      paragraphs: [{ startCp: 0, ilfo: 1 }],
      lists: [
        {
          lsid: 7,
          levels: [
            { numberFormat: 23, levelText: '\uf0b7', indentLeft: 720, indentFirstLine: -360 },
            { numberFormat: 1, levelText: '\u0001)' },
            { numberFormat: 23, levelText: '\uf0a7' },
          ],
        },
      ],
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const numbering = (await zipText(docx, 'word/numbering.xml'))!
    expect(numbering).toContain('<w:numFmt w:val="bullet"/>')
    expect(numbering).toContain('<w:numFmt w:val="decimal"/>')
    expect(numbering).toContain('<w:numFmt w:val="upperRoman"/>')
    expect(numbering).toContain('<w:lvlText w:val="%2)"/>')
    expect(numbering).toContain('<w:lvlText w:val="\u25aa"/>')
    expect(numbering).toContain('<w:ind w:left="720" w:hanging="360"/>')
    expect(numbering).toContain('<w:num w:numId="101">')
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('<w:numPr><w:ilvl w:val="0"/><w:numId w:val="101"/></w:numPr>')
  })

  it('writes the level number East Asian face next to its Latin face', async () => {
    const bytes = syntheticListDoc({
      text: 'One\r',
      paragraphs: [{ startCp: 0, ilfo: 1 }],
      fonts: ['Times New Roman', 'Arial', 'SimSun'],
      lists: [
        {
          lsid: 7,
          simple: true,
          levels: [
            {
              numberFormat: 0,
              levelText: '\u0000.',
              characterSprms: new Uint8Array([
                ...encodeSprm(0x4a4f, [1, 0]),
                ...encodeSprm(0x4a50, [2, 0]),
              ]),
            },
          ],
        },
      ],
    })
    const numbering = (await zipText(
      (await convertLegacyDocToDocx(bytes)).docx,
      'word/numbering.xml',
    ))!
    expect(numbering).toContain(
      '<w:rFonts w:ascii="Arial" w:eastAsia="SimSun" w:hAnsi="Arial" w:hint="default"/>',
    )
  })
})

describe('synthetic hyperlink conversion', () => {
  it('wraps the result runs in w:hyperlink and adds an external relationship', async () => {
    const bytes = buildSyntheticDoc({
      pieces: [
        { text: 'Visit \u0013 HYPERLINK "https://example.test/link"\u0001\u0014the site\u0015\r' },
      ],
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('<w:hyperlink r:id=')
    expect(xml).not.toContain('HYPERLINK')
    const rels = (await zipText(docx, 'word/_rels/document.xml.rels'))!
    expect(rels).toContain('Target="https://example.test/link" TargetMode="External"')
  })

  it('writes an internal bookmark link as w:anchor without a relationship', async () => {
    const bytes = buildSyntheticDoc({
      pieces: [{ text: 'Go \u0013 HYPERLINK \\l "chapter1" \u0014there\u0015\r' }],
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('<w:hyperlink w:anchor="chapter1">')
    const rels = (await zipText(docx, 'word/_rels/document.xml.rels'))!
    expect(rels).not.toContain('/hyperlink')
  })

  it('keeps the file target of a bookmark link into another document', async () => {
    const bytes = buildSyntheticDoc({
      pieces: [{ text: 'Go \u0013 HYPERLINK "other.docx" \\l "chapter1" \u0014there\u0015\r' }],
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).not.toContain('w:anchor=')
    const rels = (await zipText(docx, 'word/_rels/document.xml.rels'))!
    expect(rels).toContain('Target="other.docx#chapter1"')
  })

  it('drops the Hyperlink character style inside a TOC entry but keeps it on other links', async () => {
    // Word ignores the Hyperlink style in TOC field results (probed: black text, no underline)
    const text =
      '\u0013 TOC \\o "1-3" \\h \u0014\u0013 HYPERLINK \\l "_Toc1" \u0014Entry\u0015\u0015\r' +
      'See \u0013 HYPERLINK \\l "_Toc1" \u0014Link\u0015\r'
    const hyperlinkStyle = new Uint8Array([
      ...encodeSprm(0x2a3e, [0x01]),
      ...encodeSprm(0x6870, [0x00, 0x00, 0xff, 0x00]),
    ])
    const bytes = buildSyntheticDoc({
      pieces: [{ text }],
      stshStyles: [
        { name: 'Normal', kind: 'paragraph', sti: 0 },
        { name: 'Hyperlink', kind: 'character', sti: 85, chpxSprms: hyperlinkStyle },
      ],
      chpxFkpPages: [
        encodeChpxFkp([
          {
            fcStart: SYNTHETIC_TEXT_OFFSET,
            fcEnd: SYNTHETIC_TEXT_OFFSET + text.length * 2,
            grpprl: encodeSprm(0x4a30, [0x01, 0x00]),
          },
        ]),
      ],
    })
    const xml = (await zipText((await convertLegacyDocToDocx(bytes)).docx, 'word/document.xml'))!
    const entry = xml.slice(xml.indexOf('<w:hyperlink'), xml.indexOf('Entry</w:t>'))
    expect(entry).not.toMatch(/Hyperlink|0000FF|<w:u /)
    const link = xml.slice(xml.lastIndexOf('<w:hyperlink'), xml.indexOf('Link</w:t>'))
    expect(link).toContain('<w:rStyle w:val="Hyperlink"/>')
    expect(link).toContain('<w:color w:val="0000FF"/>')
    expect(link).toContain('<w:u w:val="single"/>')
  })

  it('passes an Office Open XML file saved under a .doc name through unchanged', async () => {
    const zip = new JSZip()
    zip.file('[Content_Types].xml', '<Types/>')
    const bytes = new Uint8Array(await zip.generateAsync({ type: 'uint8array' }))
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    expect(docx).toBe(bytes)
    expect(warnings).toEqual(['the file is already Office Open XML; it was kept as is'])
  })

  it('writes PAGE / NUMPAGES fields as live complex fields with their cached result', async () => {
    const text = 'Page \u0013 PAGE \u0014 3\u0015 of \u0013NUMPAGES\u0014 9\u0015\r'
    const bytes = buildSyntheticDoc({ pieces: [{ text }] })
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    expect(warnings).toEqual([])
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain(
      '<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t xml:space="preserve"> 3</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>',
    )
    expect(xml).toContain('<w:instrText xml:space="preserve"> NUMPAGES </w:instrText>')
    expect(xml).not.toMatch(/[\ue000-\ue002]/)
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })

  it('keeps a PAGE field whose cached result is empty', async () => {
    const text = 'Page \u0013 PAGE \u0014\u0015 end\r'
    const bytes = buildSyntheticDoc({ pieces: [{ text }] })
    const xml = (await zipText((await convertLegacyDocToDocx(bytes)).docx, 'word/document.xml'))!
    expect(xml).toContain('<w:instrText xml:space="preserve"> PAGE </w:instrText>')
    expect(xml).toMatch(
      /Page <\/w:t><\/w:r><w:r><w:fldChar w:fldCharType="begin"\/>.*?<w:fldChar w:fldCharType="end"\/><\/w:r><w:r><w:t xml:space="preserve"> end<\/w:t>/,
    )
  })
})
