const MEM_BYTES_PREFIX = 'seuoffice-mem-bytes://'
const pendingMemBytes = new Map<string, Uint8Array>()
let nextMemBytesId = 0

/**
 * Register in-memory document bytes for a one-shot handoff within the same
 * page (web bridge -> renderer), avoiding Blob copies, Blob URL leaks, and
 * `fetch(blob:)` round-trips.
 */
export function registerDocBytes(bytes: Uint8Array): string {
  // Keep the map bounded if an earlier handoff was never consumed.
  if (pendingMemBytes.size >= 8) {
    const oldest = pendingMemBytes.keys().next().value
    if (oldest !== undefined) pendingMemBytes.delete(oldest)
  }
  const url = `${MEM_BYTES_PREFIX}${++nextMemBytesId}`
  pendingMemBytes.set(url, bytes)
  return url
}

/** Fetch the bytes behind a one-shot handoff URL from the main process or web bridge. */
export async function fetchDocBytes(url: string): Promise<Uint8Array> {
  if (url.startsWith(MEM_BYTES_PREFIX)) {
    const bytes = pendingMemBytes.get(url)
    if (!bytes) throw new Error('document bytes unavailable (already consumed)')
    pendingMemBytes.delete(url)
    return bytes
  }
  const res = await fetch(url)
  if (!res.ok) throw new Error(`document bytes unavailable (${res.status})`)
  return new Uint8Array(await res.arrayBuffer())
}
