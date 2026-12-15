import { createHash } from 'node:crypto'
import { inflateRawSync } from 'node:zlib'

/** True when the bytes start with a zip local file header. */
export function isZip(b: Uint8Array): boolean {
  return b.length > 4 && b[0] === 0x50 && b[1] === 0x4b && b[2] === 0x03 && b[3] === 0x04
}

export interface ZipRecord {
  name: string
  method: number
  flags: number
  time: number
  date: number
  crc: number
  size: number
  extraLocal: string
  extraCentral: string
  comment: string
  internal: number
  external: number
  versionMade: number
  versionNeeded: number
  content: string
}

/**
 * The zip described by its records (order, names, methods, flags, dates, crc, sizes, extras,
 * attributes) and the inflated content of each, leaving out only the compressed bytes.
 */
export function describeZip(b: Uint8Array): { records: ZipRecord[]; comment: string } {
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength)
  let eocd = -1
  for (let i = b.length - 22; i >= 0; i--)
    if (v.getUint32(i, true) === 0x06054b50) {
      eocd = i
      break
    }
  if (eocd < 0) throw new Error('no end of central directory')
  const count = v.getUint16(eocd + 10, true)
  let at = v.getUint32(eocd + 16, true)
  const comment = Buffer.from(
    b.subarray(eocd + 22, eocd + 22 + v.getUint16(eocd + 20, true)),
  ).toString('hex')
  const records: ZipRecord[] = []
  for (let k = 0; k < count; k++) {
    if (v.getUint32(at, true) !== 0x02014b50) throw new Error('bad central header')
    const nameLen = v.getUint16(at + 28, true)
    const extraLen = v.getUint16(at + 30, true)
    const commentLen = v.getUint16(at + 32, true)
    const local = v.getUint32(at + 42, true)
    const name = Buffer.from(b.subarray(at + 46, at + 46 + nameLen)).toString('utf8')
    const method = v.getUint16(at + 10, true)
    const csize = v.getUint32(at + 20, true)
    const lNameLen = v.getUint16(local + 26, true)
    const lExtraLen = v.getUint16(local + 28, true)
    const dataAt = local + 30 + lNameLen + lExtraLen
    const raw = b.subarray(dataAt, dataAt + csize)
    const content = method === 0 ? Buffer.from(raw) : inflateRawSync(raw)
    records.push({
      name,
      method,
      flags: v.getUint16(at + 8, true),
      time: v.getUint16(at + 12, true),
      date: v.getUint16(at + 14, true),
      crc: v.getUint32(at + 16, true),
      size: v.getUint32(at + 24, true),
      extraLocal: Buffer.from(b.subarray(local + 30 + lNameLen, dataAt)).toString('hex'),
      extraCentral: Buffer.from(
        b.subarray(at + 46 + nameLen, at + 46 + nameLen + extraLen),
      ).toString('hex'),
      comment: Buffer.from(
        b.subarray(at + 46 + nameLen + extraLen, at + 46 + nameLen + extraLen + commentLen),
      ).toString('hex'),
      internal: v.getUint16(at + 36, true),
      external: v.getUint32(at + 38, true),
      versionMade: v.getUint16(at + 4, true),
      versionNeeded: v.getUint16(at + 6, true),
      content: createHash('sha256').update(content).digest('hex'),
    })
    at += 46 + nameLen + extraLen + commentLen
  }
  return { records, comment }
}

/** A sha-256 over the description of a zip: equal for the same records and content. */
export function zipRecordsDigest(b: Uint8Array): string {
  return createHash('sha256')
    .update(JSON.stringify(describeZip(b)))
    .digest('hex')
}
