import { createHash } from 'node:crypto'
import { readdirSync, readFileSync } from 'node:fs'
import JSZip from 'jszip'
import { expect, it } from 'vitest'
import { convertHwpToDocx } from '../src/index'

const fixtures = new URL('../../../apps/hwp/tests/fixtures/', import.meta.url)
it('matches the original body text, block counts and ordered losses on the HWP app fixtures', async () => {
  const results: Record<string, unknown> = {}
  for (const name of readdirSync(fixtures)
    .filter((n) => /\.hwpx?$/i.test(n))
    .sort()) {
    const { docx, blocks, dropped } = await convertHwpToDocx(
      new Uint8Array(readFileSync(new URL(name, fixtures))),
    )
    const zip = await JSZip.loadAsync(docx)
    const xml = await zip.file('word/document.xml')!.async('string')
    const text = [...xml.matchAll(/<w:t(?:\s[^>]*)?>([\s\S]*?)<\/w:t>/g)].map((m) => m[1]).join('')
    results[name] = { blocks, dropped, text: createHash('sha256').update(text).digest('hex') }
  }
  expect(results).toMatchSnapshot()
}, 120000)
