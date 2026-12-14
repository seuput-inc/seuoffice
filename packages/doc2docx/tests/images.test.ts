import * as CFB from 'cfb'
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
  encodePapxFkp,
  encodePicf,
  encodePictureChpx,
  encodeSprm,
} from './helpers/synthetic-doc'

function fixtureBytes(name: string): Uint8Array {
  return new Uint8Array(readFileSync(fileURLToPath(new URL('./fixtures/' + name, import.meta.url))))
}

async function zipText(docx: Uint8Array, path: string): Promise<string | undefined> {
  const zip = await JSZip.loadAsync(docx)
  const file = zip.file(path)
  return file ? file.async('string') : undefined
}

async function zipBytes(docx: Uint8Array, path: string): Promise<Uint8Array | undefined> {
  const zip = await JSZip.loadAsync(docx)
  const file = zip.file(path)
  return file ? file.async('uint8array') : undefined
}

/** a minimal but structurally valid 1x1 PNG chunk sequence (CRCs are not checked by the reader) */
function minimalPng(): Uint8Array {
  const signature = Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
  const ihdr = new Uint8Array(8 + 13 + 4)
  const ihdrView = new DataView(ihdr.buffer)
  ihdrView.setUint32(0, 13, false)
  ihdr.set([0x49, 0x48, 0x44, 0x52], 4)
  ihdrView.setUint32(8, 1, false)
  ihdrView.setUint32(12, 1, false)
  const iend = Uint8Array.from([0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82])
  const out = new Uint8Array(signature.length + ihdr.length + iend.length)
  out.set(signature, 0)
  out.set(ihdr, signature.length)
  out.set(iend, signature.length + ihdr.length)
  return out
}

/** a minimal JPEG: SOI, an APP0 marker, then EOI */
function minimalJpeg(): Uint8Array {
  return Uint8Array.from([
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0xff, 0xd9,
  ])
}

function syntheticImageDoc(options: {
  text: string
  pictures: Array<{ cp: number; fcPic: number; sprms?: Uint8Array }>
  data?: Uint8Array
}): Uint8Array {
  const runs = options.pictures.map((picture) => ({
    fcStart: SYNTHETIC_TEXT_OFFSET + picture.cp * 2,
    fcEnd: SYNTHETIC_TEXT_OFFSET + picture.cp * 2 + 2,
    grpprl: picture.sprms ?? encodePictureChpx(picture.fcPic),
  }))
  return buildSyntheticDoc({
    pieces: [{ text: options.text }],
    chpxFkpPages: [encodeChpxFkp(runs)],
    ...(options.data ? { dataStream: options.data } : {}),
  })
}

describe('image.doc: inline picture reconstruction and writer output', () => {
  const bytes = fixtureBytes('image.doc')
  const data = CFB.find(CFB.read(bytes, { type: 'buffer' }), 'Data')!.content as Uint8Array
  const expectedPng = data.slice(247, 317)

  it('writes media part, content type default, relationship and the inline drawing', async () => {
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    expect(warnings).toEqual([])
    const media = (await zipBytes(docx, 'word/media/image1.png'))!
    expect([...media]).toEqual([...expectedPng])
    const contentTypes = (await zipText(docx, '[Content_Types].xml'))!
    expect(contentTypes).toContain('<Default Extension="png" ContentType="image/png"/>')
    const rels = (await zipText(docx, 'word/_rels/document.xml.rels'))!
    expect(rels).toMatch(/Type="[^"]+\/image" Target="media\/image1\.png"/)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('<w:drawing>')
    expect(xml).toContain('<wp:extent cx="457200" cy="457200"/>')
    expect(xml).toContain('<wp:docPr id="1" name="Picture 1"/>')
    expect(xml).toContain('r:embed="rId3"')
    expect(xml.indexOf('Before image')).toBeLessThan(xml.indexOf('<w:drawing>'))
    expect(xml.indexOf('<w:drawing>')).toBeLessThan(xml.indexOf('After image'))
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })
})

describe('rich.doc: one picture, table still renders, field picture ignored', () => {
  const bytes = fixtureBytes('rich.doc')

  it('writes one drawing, keeps the stage 3c-2 table and the honest warnings', async () => {
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect((xml.match(/<w:drawing>/g) ?? []).length).toBe(1)
    expect(xml).toContain('<w:tbl>')
    expect((xml.match(/<w:drawing>/g) ?? []).length).toBe(1)
    expect(warnings.some((warning) => warning.includes('hyperlinks are not converted'))).toBe(false)
    expect(warnings.some((warning) => warning.includes('lists are not converted'))).toBe(false)
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })
})

describe('synthetic pictures', () => {
  it('scales the display size from dxaGoal and mx/my (unsigned 16-bit)', async () => {
    const png = minimalPng()
    const data = encodePicf({ payload: png, dxaGoal: 20, dyaGoal: 10, mx: 48000, my: 24000 })
    const docxBytes = syntheticImageDoc({
      text: 'Before\r\u0001\rAfter\r',
      pictures: [{ cp: 7, fcPic: 0 }],
      data,
    })
    const { docx } = await convertLegacyDocToDocx(docxBytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('<wp:extent cx="609600" cy="152400"/>')
    expect([...(await zipBytes(docx, 'word/media/image1.png'))!]).toEqual([...png])
  })

  it('turns PICF twip crops into a:srcRect and shrinks the display size', async () => {
    const png = minimalPng()
    const data = encodePicf({
      payload: png,
      dxaGoal: 2000,
      dyaGoal: 1000,
      mx: 1000,
      my: 1000,
      crop: [200, 100, 600, 0],
    })
    const docxBytes = syntheticImageDoc({ text: '\u0001\r', pictures: [{ cp: 0, fcPic: 0 }], data })
    const { docx } = await convertLegacyDocToDocx(docxBytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('<a:srcRect l="10000" t="10000" r="30000"/><a:stretch>')
  })

  it('extracts a JPEG and writes the jpeg content type default', async () => {
    const jpeg = minimalJpeg()
    const data = encodePicf({ payload: jpeg, xExt: 100, yExt: 100 })
    const docxBytes = syntheticImageDoc({ text: '\u0001\r', pictures: [{ cp: 0, fcPic: 0 }], data })
    const { docx } = await convertLegacyDocToDocx(docxBytes)
    expect(await zipBytes(docx, 'word/media/image1.jpeg')).toBeDefined()
    const contentTypes = (await zipText(docx, '[Content_Types].xml'))!
    expect(contentTypes).toContain('<Default Extension="jpeg" ContentType="image/jpeg"/>')
  })

  it('warns instead of failing when the Data stream is missing', async () => {
    const docxBytes = syntheticImageDoc({ text: '\u0001\r', pictures: [{ cp: 0, fcPic: 0 }] })
    const { docx, warnings } = await convertLegacyDocToDocx(docxBytes)
    expect((await zipText(docx, 'word/document.xml'))!).not.toContain('<w:drawing>')
    expect(warnings.some((warning) => warning.includes('no Data stream'))).toBe(true)
  })

  it('warns about unsupported EMF/WMF/DIB pictures', async () => {
    const emf = Uint8Array.from([0x01, 0x00, 0x00, 0x00, 0x6c, 0x00, 0x00, 0x00, 0x00, 0x00])
    const data = encodePicf({ payload: emf, xExt: 100, yExt: 100 })
    const docxBytes = syntheticImageDoc({ text: '\u0001\r', pictures: [{ cp: 0, fcPic: 0 }], data })
    const { docx } = await convertLegacyDocToDocx(docxBytes)
    expect((await zipText(docx, 'word/document.xml'))!).not.toContain('<w:drawing>')
  })

  it('writes two pictures with distinct media parts and relationships', async () => {
    const png = minimalPng()
    const first = encodePicf({ payload: png, xExt: 100, yExt: 100 })
    const second = encodePicf({ payload: png, xExt: 200, yExt: 100 })
    const data = new Uint8Array(first.length + second.length)
    data.set(first, 0)
    data.set(second, first.length)
    const docxBytes = syntheticImageDoc({
      text: '\u0001\rText\r\u0001\r',
      pictures: [
        { cp: 0, fcPic: 0 },
        { cp: 7, fcPic: first.length },
      ],
      data,
    })
    const { docx } = await convertLegacyDocToDocx(docxBytes)
    expect(await zipBytes(docx, 'word/media/image1.png')).toBeDefined()
    expect(await zipBytes(docx, 'word/media/image2.png')).toBeDefined()
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect((xml.match(/<w:drawing>/g) ?? []).length).toBe(2)
    expect((xml.match(/r:embed="rId\d+"/g) ?? []).length).toBe(2)
  })

  it('writes a picture that shares its paragraph with text as an inline run', async () => {
    const png = minimalPng()
    const data = encodePicf({ payload: png, xExt: 100, yExt: 100 })
    const docxBytes = syntheticImageDoc({
      text: 'A\u0001B\r',
      pictures: [{ cp: 1, fcPic: 0 }],
      data,
    })
    const { docx } = await convertLegacyDocToDocx(docxBytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    // the picture stays between its neighbours instead of moving to the paragraph end
    expect(xml).toMatch(
      /<w:t[^>]*>A<\/w:t><\/w:r><w:r><w:drawing><wp:inline.*<\/w:drawing><\/w:r><w:r>(?:<w:rPr>.*?<\/w:rPr>)?<w:t[^>]*>B<\/w:t>/,
    )
    expect(xml).not.toContain('\ue008')
  })

  it('keeps the signed OfficeArt crop so the kept region matches the frame aspect', async () => {
    const png = minimalPng()
    const data = encodePicf({
      payload: png,
      dxaGoal: 2000,
      dyaGoal: 1000,
      mx: 1000,
      my: 1000,
      shapeProps: [
        [0x0100, 0xfffff895], // cropFromTop -1899/65536 (padding)
        [0x0103, 0x0000c7ae], // cropFromRight 51118/65536
      ],
    })
    const docxBytes = syntheticImageDoc({ text: '\u0001\r', pictures: [{ cp: 0, fcPic: 0 }], data })
    const { docx } = await convertLegacyDocToDocx(docxBytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toContain('<a:srcRect t="-2898" r="78000"/>')
  })
})

describe('image parse API', () => {
  it('keeps a header story that holds only an EMBED picture and writes it inline', async () => {
    const png = minimalPng()
    const body = 'Body text\r'
    const header = '\u0013 EMBED Word.Picture.8  \u0014\u0001\u0015'
    const cp = body.length + header.indexOf('\u0001')
    const bytes = buildSyntheticDoc({
      pieces: [{ text: body }],
      headerStories: [undefined, header, undefined, undefined, undefined, undefined],
      chpxFkpPages: [
        encodeChpxFkp([
          {
            fcStart: SYNTHETIC_TEXT_OFFSET + cp * 2,
            fcEnd: SYNTHETIC_TEXT_OFFSET + cp * 2 + 2,
            grpprl: encodePictureChpx(0),
          },
        ]),
      ],
      dataStream: encodePicf({ payload: png, dxaGoal: 2028, dyaGoal: 1176, mx: 1000, my: 1000 }),
    })
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    expect(warnings).toEqual([])
    const headerXml = (await zipText(docx, 'word/header1.xml'))!
    expect(headerXml).toContain('<wp:inline')
    expect(headerXml).toContain('<wp:extent cx="1287780" cy="746760"/>')
    expect(await zipText(docx, 'word/_rels/header1.xml.rels')).toMatch(
      /Target="media\/image1\.png"/,
    )
    await expect(parseDocx(docx)).resolves.toBeDefined()
  })

  it('keeps the paragraph properties of a picture-only paragraph', async () => {
    const png = minimalPng()
    const text = 'Title\r\u0001\rBody\r'
    const cp = 6
    const bytes = buildSyntheticDoc({
      pieces: [{ text }],
      chpxFkpPages: [
        encodeChpxFkp([
          {
            fcStart: SYNTHETIC_TEXT_OFFSET + cp * 2,
            fcEnd: SYNTHETIC_TEXT_OFFSET + cp * 2 + 2,
            grpprl: encodePictureChpx(0),
          },
        ]),
      ],
      papxFkpPages: [
        encodePapxFkp([
          {
            fcStart: SYNTHETIC_TEXT_OFFSET + cp * 2,
            fcEnd: SYNTHETIC_TEXT_OFFSET + (cp + 2) * 2,
            grpprl: encodeSprm(0x2403, [1]),
          },
        ]),
      ],
      dataStream: encodePicf({ payload: png, xExt: 1440, yExt: 720 }),
    })
    const { docx } = await convertLegacyDocToDocx(bytes)
    const xml = (await zipText(docx, 'word/document.xml'))!
    expect(xml).toMatch(/<w:p><w:pPr><w:jc w:val="center"\/>.*?<\/w:pPr><w:r><w:drawing>/)
  })
})
