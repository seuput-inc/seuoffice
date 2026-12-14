// Generated with the TypeScript implementations at f10f8f43c, also run
// by the native crate. Keep the fixtures independent of the adapters.
import { createHash } from 'node:crypto'
import { writeEpub } from '../src/epub'
import type { DocumentTree } from '../src/tree'
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { structure } from '../src/structure'
import { formatStructuredPage } from '../src/structured-text'

const cases = JSON.parse(
  readFileSync(new URL('../../../crates/pdf-structure/parity.json', import.meta.url), 'utf8'),
) as Array<{ op: string; args: unknown; expected: unknown }>

describe('PDF structure native and WASM parity', () => {
  it.each(cases)('$op', ({ op, args, expected }) => {
    expect(structure(op, args)).toStrictEqual(expected)
  })
  it('preserves the legacy EPUB zip bytes for a bilingual document', async () => {
    const tree = cases.find((c) => c.op === 'export.markdown')?.args as DocumentTree
    const bytes = await writeEpub(tree, {
      title: 'Sample',
      modified: new Date('2026-01-02T03:04:05.678Z'),
    })
    expect(bytes.length).toBe(2068)
    expect(createHash('sha256').update(bytes).digest('hex')).toBe(
      'fa97c1c672abe0325087ef2b52ac58d81a4a9d2e02ae17730ec910f9f3e900e8',
    )
  })
  it('invokes the host marker once per reference in reading order', () => {
    let calls = 0
    const text = formatStructuredPage({
      page: 1,
      blocks: [
        {
          kind: 'paragraph',
          id: 'b',
          page: 1,
          pageFingerprint: 'fp',
          source: 'pdf',
          runs: [
            { kind: 'footnoteRef', id: 'first' },
            { kind: 'footnoteRef', id: 'first' },
          ],
        },
      ],
      footnotes: [{ id: 'first', page: 1, pageFingerprint: 'fp', blocks: [] }],
      footnoteMarker: (id) => id + String(++calls),
    })
    expect(text).toBe('[^first1][^first2]\n\nFootnotes:\n[^first3]')
    expect(calls).toBe(3)
  })
})
