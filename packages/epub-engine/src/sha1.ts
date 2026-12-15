/**
 * SHA-1 (FIPS 180-4), only for the IDPF font obfuscation key, by the Rust
 * engine. Not a security use.
 */
import { callEpub } from './engine'

export function sha1(data: Uint8Array): Uint8Array {
  return callEpub<Uint8Array>('sha1', [data])
}
