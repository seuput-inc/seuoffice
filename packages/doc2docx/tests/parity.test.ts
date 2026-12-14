import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import JSZip from 'jszip'
import { expect, it, vi } from 'vitest'
import { convertLegacyDocToDocx, LegacyDocError } from '../src/index'

const root = new URL('../../../', import.meta.url)
const corpus = new URL('crates/doc-converter/tests/', root)
type Expected =
  | { passthrough: true; warnings: string[] }
  | { error: string }
  | { sha256: string; warnings: string[] }

// The native suite reads the same reference. Hash decompressed parts so ZIP
// metadata, compression and ordering are independent of the producer.
async function outcome(bytes: Uint8Array): Promise<Expected> {
  try {
    const { docx, warnings } = await convertLegacyDocToDocx(bytes)
    if (docx === bytes) return { passthrough: true, warnings }
    const zip = await JSZip.loadAsync(docx)
    const digest = createHash('sha256')
    for (const name of Object.keys(zip.files).sort()) {
      const entry = zip.files[name]!
      if (!entry.dir)
        digest
          .update(name)
          .update('\0')
          .update(await entry.async('uint8array'))
          .update('\0')
    }
    return { sha256: digest.digest('hex'), warnings }
  } catch (error) {
    if (error instanceof LegacyDocError) return { error: error.code }
    throw error
  }
}

it('matches the original DOCX parts, warnings and rejection codes through WASM', async () => {
  const cases = JSON.parse(
    readFileSync(new URL('conversion-cases.json', corpus), 'utf8'),
  ) as Record<string, Expected>
  const archive = await JSZip.loadAsync(readFileSync(new URL('conversion-cases.zip', corpus)))
  const clock = vi.spyOn(Date, 'now').mockReturnValue(0)
  try {
    for (const [name, reference] of Object.entries(cases)) {
      const input = archive.file(name)
      const bytes = input ? await input.async('uint8array') : readFileSync(new URL(name, root))
      expect(await outcome(bytes), name).toEqual(reference)
    }
  } finally {
    clock.mockRestore()
  }
}, 120_000)
