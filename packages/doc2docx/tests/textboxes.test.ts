import JSZip from 'jszip'
import { describe, expect, it } from 'vitest'
import { parseDocx } from '@seuoffice/docx-engine'
import { convertLegacyDocToDocx } from '../src/index'
import { buildSyntheticDoc, type SyntheticDocOptions } from './helpers/synthetic-doc'

const BODY = 'Anchor \u0008here\rNext\r'

async function zipText(docx: Uint8Array, path: string): Promise<string | undefined> {
  const zip = await JSZip.loadAsync(docx)
  const file = zip.file(path)
  return file ? file.async('string') : undefined
}

function textBoxDoc(options: Partial<SyntheticDocOptions> = {}): Uint8Array {
  return buildSyntheticDoc({
    pieces: [{ text: BODY }],
    floatingShapes: [{ story: 'body', cp: 7, spid: 1025, rect: [1440, 720, 4320, 2160] }],
    textBoxStories: [{ spid: 1025, text: 'Hello\rWorld' }],
    ...options,
  })
}

describe('text boxes: docx output', () => {
  it('writes the box as an anchored wps shape with its paragraphs in w:txbxContent', async () => {
    const { docx, warnings } = await convertLegacyDocToDocx(textBoxDoc())
    expect(warnings).toEqual([])
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toMatch(
      /<w:document[^>]* xmlns:wps="http:\/\/schemas\.microsoft\.com\/office\/word\/2010\/wordprocessingShape"/,
    )
    const anchor =
      /<w:r><w:drawing><wp:anchor [^>]*>([\s\S]*?)<\/wp:anchor><\/w:drawing><\/w:r>/.exec(xml)
    expect(anchor).not.toBeNull()
    const body = anchor![1]!
    expect(body).toContain(
      '<wp:positionH relativeFrom="margin"><wp:posOffset>914400</wp:posOffset>',
    )
    expect(body).toContain(
      '<wp:positionV relativeFrom="margin"><wp:posOffset>457200</wp:posOffset>',
    )
    expect(body).toContain('<wp:extent cx="1828800" cy="914400"/>')
    expect(body).toContain('<wp:wrapSquare wrapText="bothSides"/>')
    expect(body).toContain(
      '<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp>',
    )
    expect(body).toContain('<wps:cNvSpPr txBox="1"/>')
    expect(body).toContain(
      '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln>',
    )
    expect(body).toMatch(
      /<wps:txbx><w:txbxContent><w:p>(?:<w:pPr>.*?<\/w:pPr>)?<w:r>(?:<w:rPr>.*?<\/w:rPr>)?<w:t[^>]*>Hello<\/w:t><\/w:r><\/w:p><w:p>.*?World.*?<\/w:p><\/w:txbxContent><\/wps:txbx>/,
    )
    expect(body).toContain(
      '<wps:bodyPr rot="0" vert="horz" wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="t" anchorCtr="0" upright="1"><a:noAutofit/></wps:bodyPr>',
    )
    const parsed = await parseDocx(docx)
    const boxes = parsed.blocks.flatMap((block) =>
      'textboxes' in block ? (block.textboxes ?? []) : [],
    )
    expect(boxes).toHaveLength(1)
    expect(JSON.stringify(boxes[0])).toContain('Hello')
    expect(boxes[0]).toMatchObject({ fill: 'FFFFFF', borderColor: '000000' })
  })

  it('writes a:noFill for unfilled boxes and keeps behind-text, page-relative placement', async () => {
    const { docx } = await convertLegacyDocToDocx(
      textBoxDoc({
        floatingShapes: [
          {
            story: 'body',
            cp: 7,
            spid: 1025,
            rect: [0, 0, 1000, 500],
            bx: 1,
            by: 1,
            wr: 3,
            belowText: true,
            props: [
              [0x01bf, 0x00100000],
              [0x01ff, 0x00080000],
            ],
          },
        ],
      }),
    )
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('behindDoc="1"')
    expect(xml).toContain('<wp:positionH relativeFrom="page">')
    expect(xml).toContain('<wp:positionV relativeFrom="page">')
    expect(xml).toContain('<wp:wrapNone/>')
    expect(xml).toContain(
      '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln></wps:spPr>',
    )
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })

  it('puts a header-anchored text box into the header part', async () => {
    const bytes = buildSyntheticDoc({
      pieces: [{ text: 'Body\r' }],
      headerStories: [undefined, 'Head \u0008er', undefined, undefined, undefined, undefined],
      floatingShapes: [{ story: 'header', cp: 5, spid: 3001, rect: [100, 200, 1100, 700], by: 2 }],
      textBoxStories: [{ story: 'header', spid: 3001, text: 'Boxed' }],
    })
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    expect(warnings).toEqual([])
    const headerXml = (await zipText(docx, 'word/header1.xml'))!
    expect(headerXml).toContain(
      'xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"',
    )
    expect(headerXml).toMatch(/<w:txbxContent><w:p>.*?Boxed.*?<\/w:p><\/w:txbxContent>/)
    expect(headerXml).toContain(
      '<wp:positionV relativeFrom="page"><wp:posOffset>127000</wp:posOffset>',
    )
    expect((await zipText(docx, 'word/document.xml'))!).not.toContain('<wps:')
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })
})
