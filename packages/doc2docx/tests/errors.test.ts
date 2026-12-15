import * as engine from '@seuoffice/engine-wasm'
import { describe, expect, it, vi } from 'vitest'
import { LEGACY_DOC_LIMITS, LegacyDocError, convertLegacyDocToDocx } from '../src/index'
import { fixtureBytes } from './helpers/fixtures'
import { buildCompound, buildSyntheticDoc, encodeClx } from './helpers/synthetic-doc'

/** run a reader call and return its LegacyDocError code (fails on success or another error type) */
async function errorCode(run: () => Promise<unknown>): Promise<string> {
  try {
    await run()
  } catch (error) {
    expect(error).toBeInstanceOf(LegacyDocError)
    return (error as LegacyDocError).code
  }
  throw new Error('expected the reader to throw a LegacyDocError')
}

const ONE_PIECE = [{ text: 'body\r' }]

describe('legacy .doc container errors', () => {
  it('checks the byte limit before passing the document to WASM', async () => {
    const call = vi.spyOn(engine, 'engineCall').mockReturnValue({
      header: { warnings: [] },
      blobs: [new Uint8Array()],
    })
    try {
      // Exercise the boundary without allocating hundreds of MiB in the test.
      const sized = (byteLength: number) =>
        Object.defineProperty(new Uint8Array(), 'byteLength', { value: byteLength })
      const { maxBytes } = LEGACY_DOC_LIMITS
      expect(await errorCode(() => convertLegacyDocToDocx(sized(maxBytes + 1)))).toBe(
        'limits_exceeded',
      )
      expect(call).not.toHaveBeenCalled()
      await convertLegacyDocToDocx(sized(maxBytes))
      expect(call).toHaveBeenCalledOnce()
    } finally {
      call.mockRestore()
    }
  })

  it('rejects an empty file as not_cfb', async () => {
    expect(await errorCode(() => convertLegacyDocToDocx(new Uint8Array(0)))).toBe('not_cfb')
  })

  it('rejects a plain-text file as not_cfb', async () => {
    const bytes = new TextEncoder().encode('This is not an OLE2 compound document at all.')
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('not_cfb')
  })

  it('preserves an already converted ZIP without repackaging it', async () => {
    const bytes = Uint8Array.from([0x50, 0x4b, 0x03, 0x04, 0, 0, 0, 0, 0, 0])
    expect((await convertLegacyDocToDocx(bytes)).docx).toEqual(bytes)
  })

  it('reports a truncated OLE2 header as truncated', async () => {
    const bytes = fixtureBytes('text-basic').slice(0, 200)
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('truncated')
  })

  it('reports a truncated CFB body as a LegacyDocError', async () => {
    const bytes = fixtureBytes('text-basic').slice(0, 4000)
    await expect(convertLegacyDocToDocx(bytes)).rejects.toBeInstanceOf(LegacyDocError)
  })

  it('rejects a container without a WordDocument stream', async () => {
    const bytes = buildCompound([['1Table', Uint8Array.from([0x02, 4, 0, 0, 0, 0, 0, 0, 0])]])
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('missing_stream')
  })

  it('rejects a header whose table stream is missing', async () => {
    const bytes = buildSyntheticDoc({ pieces: ONE_PIECE, omitTableStream: true })
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('missing_stream')
  })
})

describe('legacy .doc FIB errors', () => {
  it('rejects a bad FibBase.wIdent', async () => {
    expect(
      await errorCode(() => convertLegacyDocToDocx(buildSyntheticDoc({ wIdent: 0x1234 }))),
    ).toBe('bad_fib')
  })

  it('rejects a Word 6/95 document (nFib 0x0065) as unsupported_version', async () => {
    expect(await errorCode(() => convertLegacyDocToDocx(buildSyntheticDoc({ nFib: 0x0065 })))).toBe(
      'unsupported_version',
    )
  })

  it('rejects a newer-than-Word-2003 format as unsupported_version', async () => {
    expect(await errorCode(() => convertLegacyDocToDocx(buildSyntheticDoc({ nFib: 0x0113 })))).toBe(
      'unsupported_version',
    )
  })

  it('rejects an encrypted document', async () => {
    expect(
      await errorCode(() =>
        convertLegacyDocToDocx(buildSyntheticDoc({ encrypted: true, pieces: ONE_PIECE })),
      ),
    ).toBe('encrypted')
  })

  it('rejects a header without fcClx/lcbClx', async () => {
    expect(await errorCode(() => convertLegacyDocToDocx(buildSyntheticDoc({ lcbClx: 0 })))).toBe(
      'bad_fib',
    )
  })
})

describe('legacy .doc CLX / piece-table errors', () => {
  it('rejects an unknown CLX record type', async () => {
    const bytes = buildSyntheticDoc({ clx: Uint8Array.from([0x03, 0, 0, 0, 0]) })
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('bad_clx')
  })

  it('rejects a Pcdt payload that is not 12n+4 bytes', async () => {
    const clx = new Uint8Array(5 + 13)
    clx[0] = 0x02
    new DataView(clx.buffer).setUint32(1, 13, true)
    const bytes = buildSyntheticDoc({ clx })
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('bad_clx')
  })

  it('rejects non-monotonic piece boundaries', async () => {
    const clx = encodeClx([0, 10, 5], [{ fc: 2048 }, { fc: 2048 }])
    const bytes = buildSyntheticDoc({ clx, ccpText: 5 })
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('bad_piece_table')
  })

  it('rejects a piece whose text range lies outside the WordDocument stream', async () => {
    const clx = encodeClx([0, 5], [{ fc: 1 << 20 }])
    const bytes = buildSyntheticDoc({ clx, ccpText: 5 })
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('bad_piece_table')
  })

  it('rejects a CLX range that lies outside the table stream', async () => {
    const clx = encodeClx([0], [])
    const bytes = buildSyntheticDoc({ clx, lcbClx: 999 })
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('bad_clx')
  })

  it('rejects a ccpText the piece table does not cover', async () => {
    const bytes = buildSyntheticDoc({ pieces: [{ text: 'abc' }], ccpText: 10 })
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('bad_piece_table')
  })

  it('rejects a CLX with no Pcdt record (Prc only)', async () => {
    const bytes = buildSyntheticDoc({ clx: Uint8Array.from([0x01, 2, 0, 0xaa, 0xbb]) })
    expect(await errorCode(() => convertLegacyDocToDocx(bytes))).toBe('bad_clx')
  })

  it('exposes the error codes and an actionable message', async () => {
    expect.assertions(4)
    try {
      await convertLegacyDocToDocx(buildSyntheticDoc({ encrypted: true, pieces: ONE_PIECE }))
    } catch (error) {
      expect(error).toBeInstanceOf(LegacyDocError)
      const failure = error as LegacyDocError
      expect(failure.code).toBe('encrypted')
      expect(failure.message).toContain('password')
      expect(failure.message).toContain('Word or LibreOffice')
    }
  })
})
