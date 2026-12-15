// Decks the parity cases read: the tracked .pptx files of the repository and
// the gate's built decks, opened by @seuoffice/pptx-engine (the live engine:
// what the render layer is handed in the product). A case module adds decks
// of its own (pptxgenjs is a dev dependency) through `openBytes`.
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { openPptx, type OpenedPptx } from '@seuoffice/pptx-engine'
import { builtDecks } from '../built'

const here = dirname(fileURLToPath(import.meta.url))
export const repoRoot = resolve(here, '../../..')

export interface NamedDeck {
  name: string
  opened: OpenedPptx
}

/** Opens `bytes`; null where the engine refuses them. */
export async function openBytes(name: string, bytes: Uint8Array): Promise<NamedDeck | null> {
  try {
    return { name, opened: await openPptx(bytes) }
  } catch {
    return null
  }
}

/** Every tracked .pptx and every built deck the engine opens. */
export async function corpusDecks(): Promise<NamedDeck[]> {
  const tracked = execFileSync('git', ['ls-files', '-z', '*.pptx'], {
    cwd: repoRoot,
    encoding: 'utf8',
  })
    .split('\0')
    .filter(Boolean)
  const out: NamedDeck[] = []
  for (const path of tracked) {
    const deck = await openBytes(path, readFileSync(resolve(repoRoot, path)))
    if (deck) out.push(deck)
  }
  for (const [name, bytes] of await builtDecks()) {
    const deck = await openBytes(name, bytes)
    if (deck) out.push(deck)
  }
  return out
}
