import { createRequire } from 'node:module'
import { readFileSync, readdirSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { expect, it } from 'vitest'
import { docxToHwp } from '../src/convert'
import { HwpEngine } from '../src/engine'
import { CORPUS, FIXTURES } from './helpers/paths'
import { readBack } from './helpers/read-back'

// Captured from files written by the original converter. Reopening avoids
// comparing timestamps and the internal ordering of ZIP directory entries.
it('reopens HWP and HWPX with the original text, geometry, tables, fields and losses', async () => {
  const engine = await HwpEngine.start(
    readFileSync(createRequire(import.meta.url).resolve('@rhwp/core/rhwp_bg.wasm')),
  )
  const hashes: Record<string, string> = {}
  for (const folder of [FIXTURES, CORPUS]) {
    for (const file of readdirSync(folder)
      .filter((f) => f.endsWith('.docx'))
      .sort()) {
      const input = new Uint8Array(readFileSync(`${folder}/${file}`))
      for (const format of ['hwp', 'hwpx'] as const) {
        const { bytes, losses } = await docxToHwp(input, format, engine)
        const output = await readBack(engine, bytes)
        const content = JSON.stringify([output, losses], (_key, value: unknown) => {
          if (value && typeof value === 'object' && !Array.isArray(value))
            return Object.fromEntries(
              Object.entries(value).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)),
            )
          return value
        })
        hashes[`${file}.${format}`] = createHash('sha256').update(content).digest('hex')
      }
    }
  }
  expect(hashes).toMatchInlineSnapshot(`
    {
      "01-simple-english.docx.hwp": "0421845174c006186e9e5b4040e0a38e48578d511156dc23dddc59404b3be044",
      "01-simple-english.docx.hwpx": "8d8c6d2ed99e3d440f4fc871548f099a58556207ca930f25999320e614c3b4c3",
      "02-chinese-long-docgrid.docx.hwp": "d762b004055896a772d7208c57216a2a4167c624518a3cd901a2c0e7944969dd",
      "02-chinese-long-docgrid.docx.hwpx": "d32baea5faf3619cc70a16b9a19e4e31338c585b7b828ea33ab902a1efd05dd2",
      "03-mixed-lang.docx.hwp": "f8c8b135374f8d54b776757c27e97f554431f7e7738e6e038b6c135656f42165",
      "03-mixed-lang.docx.hwpx": "f0167117b461883c537d044084d3685774fb70bd1b46093e85984fcfbaf56543",
      "04-headings-keepnext.docx.hwp": "72c6ebba0967f6e2f24f3af7bae1425a39c64ab674499a6cbb2d062e24b19942",
      "04-headings-keepnext.docx.hwpx": "7d9dfa9ae6a242b4222f8b4d572d6b7a2ca1af35c83865fe2db95a9b6af7117a",
      "05-long-table.docx.hwp": "31685a4cb15ade152e94c316c68e64beeeb3cf548ae84d467a333f20ac7933a0",
      "05-long-table.docx.hwpx": "b83f1c9c1a85541c07a0a4a245fd5478e7ce0423492799ee43efa6c1779b379c",
      "06-with-footnotes.docx.hwp": "01416adfd3a0cd11ef8592f322a54b3299d7c62d12723678faf91c7e7c5141c9",
      "06-with-footnotes.docx.hwpx": "ea2693fe6311e5a46e5c1b0aabe628bc0358288fcf761394726a4017db1ada21",
      "07-page-breaks.docx.hwp": "eda2ffa5977995fc1c9ce7c0462abf75581c0aacb5db9b276e14ff64570837c2",
      "07-page-breaks.docx.hwpx": "4a78f6d728d3a009b60b5a17f24bcc4424fc4df32ea8f3cbeb5cac09e183c9c4",
      "08-multi-section-paper.docx.hwp": "9fa8b87910529c2204939db3265d0aa871f653b835e11a2fb744b7e398c8a6e2",
      "08-multi-section-paper.docx.hwpx": "ebabd76c66d6376f6d708ef7e78c347c849fedfb27bb29e9f3db457288e21b45",
      "09-large-paragraph.docx.hwp": "250a00377613b9723ad2eab215f4ab33b1eb08d79864204ed00a661b103828b5",
      "09-large-paragraph.docx.hwpx": "5eac2f20839a2b64a27c45fa5d30f43a60743031cf66838f641af1933b1cfc7d",
      "10-cn-official-doc.docx.hwp": "f9d90fa06ebfa3df838e5cbf8e699a951556f4f0f5c644e255cbe2b83df843c2",
      "10-cn-official-doc.docx.hwpx": "359be338b8b54f0a6abeb74488e4f3c53637c3640b1a27d14f37b1e0997fc237",
      "11-multi-tables.docx.hwp": "3a0b1688f60d861588ef7cb7ef68397778d296abf485e3c81439e98c8da1853f",
      "11-multi-tables.docx.hwpx": "69cbfe8169acfb6d87ae8d6831ca29d80ec9e37207240cfab06b6b79328103cc",
      "12-orphan-heading.docx.hwp": "4a8767bf2554b5972af970177ff65263c6e167f74d02c98c08f878e0135eac7e",
      "12-orphan-heading.docx.hwpx": "bf942094d42d4e27d02738e4fcc0b603e03b347cf3853044e6ef045c969586d8",
      "13-english-report.docx.hwp": "d3181a28cecc3ebcec25cc5cc1a22ad032b4f379f5f79afb5b3f69e3fcad3085",
      "13-english-report.docx.hwpx": "4dc27aea5ba9e8fcddca4864cbf5fb511e9dea3b7b98e48e2534dcf5f6cff92a",
      "14-chinese-no-docgrid.docx.hwp": "7d6603e119a1c37d2a77c5f006b6186f8bebe25bcb515b500d5d0bdf28ba6555",
      "14-chinese-no-docgrid.docx.hwpx": "f8b17f67261c1bc71a5ca6a1e6734f70247af61810e85266602c3234ba32dc25",
      "15-mixed-content.docx.hwp": "432214e218e19a0aee157dfefe5491779a176e98426faffddca97002b44118fc",
      "15-mixed-content.docx.hwpx": "0d5635c5fbfcd299f4869ffb017fa5aa1144406a3caa064409debe9f7874546b",
      "16-numbered-list.docx.hwp": "7b9aca44e928feaaa5a9ea7d36c1e29d1660f1710796146f57dcfa9943668d69",
      "16-numbered-list.docx.hwpx": "730918b45a11213e9fd7821813a72fc4f0a59302cc12d29f6ad78fe6f54f3750",
      "17-single-page.docx.hwp": "1977831d0763e92bcd76800f85b2492ee32a8f5441b4c3fa462c788faf48f4b5",
      "17-single-page.docx.hwpx": "9c822e5f88b2f5682c465dbbd97e469bd0f130afb755486e3c454cff4ec71415",
      "18-page-break-before.docx.hwp": "059327ff28cca22013a9df23df7ee476bccd872d41c82fff90794ed67affd25a",
      "18-page-break-before.docx.hwpx": "0e8d9f97a2df4f8ddcbfd9ede847e094e5b0145d59ad19d6a91298cee30f9072",
      "19-oversized-table.docx.hwp": "d4d003ce6a29c1178b041d6df7f752b3fb822cdde38cdc3a3ca3b9398aaa7d0c",
      "19-oversized-table.docx.hwpx": "d617bb3c0b1da17d6dc472e0342598e6e6669c1dae8ccf25d9f56a8c8c3f3f82",
      "20-cn-short-report.docx.hwp": "29a3bc7a52aa777aaa2f445d2373ddae5d146f3ec34b746b244038d86379ad18",
      "20-cn-short-report.docx.hwpx": "8e978f719fa7d51f77388e49537172ddf8d52c14fa2066eea6281b60fc685b21",
      "21-continuous-section.docx.hwp": "09ece7d43fff69447b9527366289bb2d19d1809731e8e02007e8052f98f1ccca",
      "21-continuous-section.docx.hwpx": "7e207e7a763ef2db927deb1221446e3e750aac9697ffeaca9c65a601a5480189",
      "22-two-columns.docx.hwp": "6588f3bc580c4059a17ab500a624454378aa6c880bdfddc0005642f7e770179f",
      "22-two-columns.docx.hwpx": "60b0a749ff6aab0b1e58f696408c7053e65d9d5b6d17d1d07088b2fa67abab7c",
      "23-tblheader-repeat.docx.hwp": "fcdfb609239995133b24ca8ac47181b83e680de5d41c9f1044f4be61c7290c49",
      "23-tblheader-repeat.docx.hwpx": "7411737ab56900fee24a97ab0191d8ff6450a01c5c2814e0cd29ae4c25c6a1cf",
      "24-header-footer-strips.docx.hwp": "7303edc767c812d257be4d8f15aea1e7a5d569ecd5dd1c51c73b115c4186ff45",
      "24-header-footer-strips.docx.hwpx": "25f4cecbd9ea33c6765c2a26f51135dfdd10a3ba6bb139956572e9db25440616",
      "deep.docx.hwp": "d7ae0def9be47d0805ea823aa991355bae955fdb5a24444f9347ea4545ac82ed",
      "deep.docx.hwpx": "6153964f9bf1a6196cec99ac827ec784e1d976fc00ac4dac01bb02bb8c24aa7a",
      "fixture-kitchen-sink.docx.hwp": "f29900482e97785f3715242e7133a5b75b18b8f992728d7e293edbf06d84e53e",
      "fixture-kitchen-sink.docx.hwpx": "a5353f098223ab18603dbd514d5b5a3357825d66dfca3fffe0d0ccdbce43ea5d",
      "fixture-simple.docx.hwp": "1f0dc3ee69d1f4fcd693cd417d2506a2a7c9df0cb2106fd1fd8be45b43c034fe",
      "fixture-simple.docx.hwpx": "dcfd41dd0bf3ba81f1f9aa7ce0708b1cde90cfd0dafd61c79507c8a23d0473b0",
      "kitchen-sink.docx.hwp": "f29900482e97785f3715242e7133a5b75b18b8f992728d7e293edbf06d84e53e",
      "kitchen-sink.docx.hwpx": "a5353f098223ab18603dbd514d5b5a3357825d66dfca3fffe0d0ccdbce43ea5d",
      "nested.docx.hwp": "4cb1ea789ce0ab3f553de17d3b7c56603680033088248eafe051788a702fdb4e",
      "nested.docx.hwpx": "c0af5ecac2eb18865e376e19de0891dadf63767ff285645949c50e9e783bebb7",
      "notice.docx.hwp": "bbbb939cab7ab5062c325d57c1f5d7cb2978c50a6cb2f116d4194936ae180751",
      "notice.docx.hwpx": "96901b5cc9cbb2e5999a4a034192b5081e2dd4d58ffb247e7c61d0ddbbe924ab",
      "simple.docx.hwp": "1f0dc3ee69d1f4fcd693cd417d2506a2a7c9df0cb2106fd1fd8be45b43c034fe",
      "simple.docx.hwpx": "dcfd41dd0bf3ba81f1f9aa7ce0708b1cde90cfd0dafd61c79507c8a23d0473b0",
      "tabs.docx.hwp": "cba30c46881845e558535097468ca6052ed17640f119e902ef5a4b4414d3f47d",
      "tabs.docx.hwpx": "d531cb9e2feb022d4d348577085ad0479d63ae744740931e63797715e69059ed",
    }
  `)
}, 120000)
