import { readFileSync } from 'node:fs'
import JSZip from 'jszip'
import { expect, it } from 'vitest'
import { convertPptToPptx } from '../../ppt2pptx/src/index'
import { convertOdpToPptx } from '../src/index'

type Encoded = string | string[]
interface Case {
  name: string
  legacy: boolean
  input: Encoded
  expected: {
    error?: string
    slides: number
    warnings: string[]
    dropped: [string, number][]
    parts: Record<string, Encoded>
  }
}

// Captured by the TypeScript codecs and frozen PPTX engine before their removal.
const { cases } = JSON.parse(
  readFileSync(
    new URL('../../../crates/doc-converter/src/interop/reference-output.json', import.meta.url),
    'utf8',
  ),
) as { cases: Case[] }
const join = (v: Encoded) => (typeof v === 'string' ? v : v.join(''))
it.each(cases)('matches TypeScript through WASM for $name', async ({ legacy, input, expected }) => {
  const data = Buffer.from(join(input), 'base64')
  const result = legacy ? convertPptToPptx(data) : convertOdpToPptx(data)
  if (expected.error !== undefined) {
    await expect(result).rejects.toMatchObject({ message: expected.error })
    return
  }
  const value = await result
  const ppt = 'slideCount' in value
  expect(ppt ? value.slideCount : value.slides).toBe(expected.slides)
  expect(ppt ? value.warnings : []).toEqual(expected.warnings)
  expect(ppt ? [] : value.dropped.map((d) => [d.what, d.count])).toEqual(expected.dropped)
  const zip = await JSZip.loadAsync(ppt ? value.bytes : value.pptx)
  const names = Object.keys(zip.files).filter(
    (name) =>
      !zip.files[name]!.dir &&
      (legacy ||
        name === 'ppt/presentation.xml' ||
        name.startsWith('ppt/slides/') ||
        name.startsWith('ppt/media/')),
  )
  expect(names.sort()).toEqual(Object.keys(expected.parts).sort())
  for (const name of names) {
    const entry = zip.file(name)!
    const actual = /\.(xml|rels)$/.test(name)
      ? (await entry.async('string')).replace(
          /(<a16:creationId\b[^>]*\bid=")\{[0-9a-f-]{36}\}(")/gi,
          '$1{UUID}$2',
        )
      : await entry.async('base64')
    expect(actual, name).toBe(join(expected.parts[name]!))
  }
})
