import { createHash } from 'node:crypto'
import { readFileSync, readdirSync } from 'node:fs'
import { parseDocx } from '@seuoffice/docx-engine'
import { expect, it } from 'vitest'
import { lowerDocument } from '../src/lower'
import { LossLedger } from '../src/losses'
import { CORPUS, FIXTURES } from './helpers/paths'

// Snapshot every value sent to the writer by the original converter. Sort
// object keys so that only the order of paragraphs, runs and cells matters.
function canonical(_key: string, value: unknown): unknown {
  if (value instanceof Uint8Array) return Buffer.from(value).toString('base64')
  if (value instanceof Map) return Object.fromEntries([...value.entries()].sort())
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    return Object.fromEntries(
      Object.entries(value).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)),
    )
  }
  return value
}

it('matches the original Hangul plans and ordered loss reports', async () => {
  const hashes: Record<string, string> = {}
  for (const folder of [FIXTURES, CORPUS]) {
    for (const file of readdirSync(folder)
      .filter((f) => f.endsWith('.docx'))
      .sort()) {
      const parsed = await parseDocx(new Uint8Array(readFileSync(`${folder}/${file}`)))
      const ledger = new LossLedger()
      const plan = lowerDocument(parsed, ledger)
      const content = JSON.stringify([plan, ledger.list()], canonical)
      hashes[file] = createHash('sha256').update(content).digest('hex')
    }
  }
  expect(hashes).toMatchInlineSnapshot(`
    {
      "01-simple-english.docx": "d7f8494d1e09870b3d8cf0b71db56f53078ce1f0e6f9578890139c66b63c9302",
      "02-chinese-long-docgrid.docx": "5e457192bce20d16360c536a441e7f6bd976614f36caa5d87572f59692e3d0ef",
      "03-mixed-lang.docx": "47c364da9eace0f3bf58de191c63ba9f510e3a53a6c4e6c384d47d41087ba4de",
      "04-headings-keepnext.docx": "3b71ff4ab31fb26eec0d91810b56f21af10d81d544c7e5dd6a24304648d57d15",
      "05-long-table.docx": "1756bf0abf7d244b2533ba17fb0dcd533feb62d8fabc11c216a090e38686a6cd",
      "06-with-footnotes.docx": "45686a140b83087d2e45c5787b07ba5f19f358c640598aecc0dd90d89a3a8cd4",
      "07-page-breaks.docx": "a3637800929b980d9d51d4cb305b75c90df5551073dcc3ca232fc437ba979935",
      "08-multi-section-paper.docx": "9854a4d18f99e4ae39302e8086e5e218cc1089795cffd7324f08ac8655176c3c",
      "09-large-paragraph.docx": "10231d7ff42d9f668da17a5185d5d985da8322f0c32b4bb1179f28a20eeb3b4f",
      "10-cn-official-doc.docx": "36f3ac0ee293725601d8a1a29cef4693585d3475fb9956e2592a998117486ebe",
      "11-multi-tables.docx": "58be3fdf62f459d7904ab5fd59e08eb51d6bc52787c790d39c3933430083bbbb",
      "12-orphan-heading.docx": "8681aca23f3a0ae8ddcde60d8d683b9f4a379e7eba9011f691c3dffc25c18faa",
      "13-english-report.docx": "1072a1d642589330a783b1204066c4c06429b36c025b6cc3fed004064d569438",
      "14-chinese-no-docgrid.docx": "4057dd189487bd40c0267110b482843eb68502a972a7360798f03028aeb26354",
      "15-mixed-content.docx": "bf8bf32844f22ea219aab8321f9bd4a6356defc2dfd5fb90e92314ae2ca15541",
      "16-numbered-list.docx": "6a5cf4072552cdff2752c404f43645c5d89710473e4305d15331b0b32963c281",
      "17-single-page.docx": "4b525b72c80e222c4cf89819fd8b4a6b2db4de612f137d6db927b200a612a454",
      "18-page-break-before.docx": "ceeee18a0883bd921d6e369010d5a0965e69020375b887b25782eaacd03460c6",
      "19-oversized-table.docx": "1f0ab6d5fed9072d293bb88196327d454cb94497659d83511fc94651c3afabdc",
      "20-cn-short-report.docx": "851041171d3d1876ec36083a9a6fee1a846a9333b3457834013c302afb626b98",
      "21-continuous-section.docx": "be13fa777ba5b3ef933b4843b920cbc65895324ecd260151ab2918a919043dbf",
      "22-two-columns.docx": "1e92ccdb9f333decec58c6d438cb1ae989de73b1030b52b1f8fa09e9d7a63f38",
      "23-tblheader-repeat.docx": "dc943d486e133d7ffc96f38b88574ba14309862f7a18bcf9a1da9ff6ef016cdb",
      "24-header-footer-strips.docx": "5b7fa98fe8f7651fc3f859b786b59d43eaf6a86f813d1577a20a5e49693d2999",
      "deep.docx": "e892bfc2fccaadead70b767082f39e0d85f98a108be6ad0ab4f91694801651eb",
      "fixture-kitchen-sink.docx": "eb1cb217f4f627ac2f2455091bc9aab01bd38296c6e79e0c7a0891309b2e90be",
      "fixture-simple.docx": "232178420ac537666a4a164e642b2d75b75d9d84a33e762a4fb5b95c343e8b0b",
      "kitchen-sink.docx": "eb1cb217f4f627ac2f2455091bc9aab01bd38296c6e79e0c7a0891309b2e90be",
      "nested.docx": "3484481c4e2d45218480ab0ae63ee0e55f2d1e91e5e1f74d74ce20f05562d8ef",
      "notice.docx": "9494612464de83d9d2b25a95d13eec0c03e996176948eda98a52cb749443ca83",
      "simple.docx": "232178420ac537666a4a164e642b2d75b75d9d84a33e762a4fb5b95c343e8b0b",
      "tabs.docx": "086d377a3901147d3728d87474ceee084923e2d4cc79fb6d0e78b540fddbfb45",
    }
  `)
})
