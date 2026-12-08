import { describe, expect, it } from 'vitest'
import { fetchDocBytes, registerDocBytes } from '../src/renderer/doc-bytes'

describe('doc-bytes zero-copy memory handoff', () => {
  it('hands off registered Uint8Array without copying and consumes the handle once', async () => {
    const payload = new Uint8Array([0x50, 0x4b, 0x03, 0x04, 1, 2, 3, 4])
    const handle = registerDocBytes(payload)
    expect(handle.startsWith('seuoffice-mem-bytes://')).toBe(true)

    const fetched = await fetchDocBytes(handle)
    expect(fetched).toBe(payload)
    expect(Array.from(fetched)).toEqual([0x50, 0x4b, 0x03, 0x04, 1, 2, 3, 4])

    await expect(fetchDocBytes(handle)).rejects.toThrow(/unavailable/)
  })

  it('still decodes standard base64 data URLs', async () => {
    const fetched = await fetchDocBytes('data:application/octet-stream;base64,UEsDBA==')
    expect(Array.from(fetched)).toEqual([0x50, 0x4b, 0x03, 0x04])
  })
})
