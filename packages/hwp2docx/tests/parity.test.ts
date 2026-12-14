import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { crc32, inflateSync } from 'node:zlib'
import JSZip from 'jszip'
import { expect, it } from 'vitest'
import { convertHwpToTiptap, convertHwpxToDocx, hwpToHwpx, bmpToPng } from '../src/index'

const header = `<hh:head><hh:refList>
  <hh:fontface lang="HANGUL"><hh:font id="0" face="바탕체"/></hh:fontface>
  <hh:charPr id="0" height="1100" textColor="#010203"><hh:fontRef hangul="0"/><hh:spacing hangul="-4"/><hh:bold/></hh:charPr>
  <hh:numbering id="3"><hh:paraHead level="1" numFormat="HANGUL_SYLLABLE" autoIndent="1">^1.</hh:paraHead></hh:numbering>
  <hh:paraPr id="8"><hh:heading type="NUMBER" idRef="3" level="0"/><hh:lineSpacing type="PERCENT" value="160"/></hh:paraPr>
</hh:refList></hh:head>`

it('matches all parts and Tiptap output from the TypeScript converter', async () => {
  const archive = new JSZip()
  archive.file('Contents/header.xml', header)
  archive.file(
    'Contents/section0.xml',
    `<hs:sec>
    <hp:p paraPrIDRef="8"><hp:run charPrIDRef="0">
      <hp:secPr><hp:pagePr landscape="NARROWLY"><hp:margin top="2000" left="3000" bottom="2200" right="2000"/></hp:pagePr></hp:secPr>
      <hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" sideChar="-"/><hp:pageHiding hidePageNum="1"/></hp:ctrl>
      <hp:t>가나다 ABC<hp:fwSpace/>&amp; 12<hp:lineBreak/>본문</hp:t>
      <hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>표</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tr></hp:tbl>
    </hp:run></hp:p>
    <hp:p paraPrIDRef="8"><hp:run charPrIDRef="0"><hp:t>둘째</hp:t><hp:equation/></hp:run></hp:p>
  </hs:sec>`,
  )
  const { docx, ...result } = await convertHwpToTiptap(
    await archive.generateAsync({ type: 'uint8array' }),
  )
  const zip = await JSZip.loadAsync(docx)
  const hashes: Record<string, string> = {}
  for (const name of Object.keys(zip.files).sort()) {
    const part = zip.file(name)
    if (!part) continue
    const xml = (await part.async('string')).replace(/\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ/g, 'TIME')
    hashes[name] = createHash('sha256').update(xml).digest('hex')
  }
  expect({ hashes, result }).toMatchSnapshot()
})

it('refuses oversized input before either WASM allocation', async () => {
  const bytes = new Uint8Array(128 * 1024 * 1024 + 1)
  for (const convert of [convertHwpxToDocx, hwpToHwpx]) {
    await expect(convert(bytes)).rejects.toMatchObject({ code: 'limits_exceeded' })
  }
})

it('preserves an editable binary document across the rhwp export and import', async () => {
  const core = await import('@rhwp/core')
  core.initSync({
    module: readFileSync(createRequire(import.meta.url).resolve('@rhwp/core/rhwp_bg.wasm')),
  })
  const source = core.HwpDocument.createEmpty()
  try {
    source.createBlankDocument()
    source.insertText(0, 0, 0, '문서 123')
    const input = source.exportHwp()
    const { docx, ...result } = await convertHwpToTiptap(input)
    const zip = await JSZip.loadAsync(docx)
    const xml = await zip.file('word/document.xml')!.async('string')
    expect(xml).toContain('문서 123')
    expect({ result, xml }).toMatchSnapshot()
  } finally {
    source.free()
  }
})

it('writes complete PNG chunks and RGB pixels in display order', () => {
  const bmp = Buffer.alloc(70)
  bmp.write('BM')
  bmp.writeUInt32LE(70, 2)
  bmp.writeUInt32LE(54, 10)
  bmp.writeUInt32LE(40, 14)
  bmp.writeUInt32LE(2, 18)
  bmp.writeUInt32LE(2, 22)
  bmp.writeUInt16LE(1, 26)
  bmp.writeUInt16LE(24, 28)
  bmp.set([255, 0, 0, 255, 255, 255, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0], 54)
  const png = Buffer.from(bmpToPng(bmp)!)
  expect(png.subarray(0, 8).toString('hex')).toBe('89504e470d0a1a0a')
  const chunks: Record<string, Buffer> = {}
  for (let pos = 8; pos < png.length;) {
    const length = png.readUInt32BE(pos)
    const end = pos + 8 + length
    expect(crc32(png.subarray(pos + 4, end))).toBe(png.readUInt32BE(end))
    chunks[png.toString('ascii', pos + 4, pos + 8)] = png.subarray(pos + 8, end)
    pos = end + 4
  }
  expect(Object.keys(chunks)).toEqual(['IHDR', 'IDAT', 'IEND'])
  expect([...chunks.IHDR]).toEqual([0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0])
  expect([...inflateSync(chunks.IDAT)]).toEqual([
    0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 255, 255, 255, 255,
  ])
})
