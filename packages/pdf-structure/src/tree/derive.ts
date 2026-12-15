import { structure } from '../structure'
import { TreePayload } from './payload'
import type { DocumentTree, InlineRun } from './types'

export interface TextUnit {
  key: string
  runs: InlineRun[]
  /** the block the unit belongs to (the table for cell units) */
  blockId: string
  page: number
  pageFingerprint: string
}

export type Translations = ReadonlyMap<string, InlineRun[]>

export const cellKey = (tableId: string, row: number, col: number, k: number): string =>
  `${tableId}#${row}.${col}.${k}`

export function textUnits(tree: DocumentTree): TextUnit[] {
  return structure('tree.units', new TreePayload().encode(tree))
}

function derive(
  tree: DocumentTree,
  lang: string,
  tr: Translations,
  bilingual: boolean,
): DocumentTree {
  const payload = new TreePayload()
  return payload.restore(
    structure<DocumentTree>('tree.derive', {
      tree: payload.encode(tree),
      lang,
      translations: Object.fromEntries(tr),
      bilingual,
    }),
  )
}

export function deriveTranslatedTree(
  tree: DocumentTree,
  lang: string,
  tr: Translations,
): DocumentTree {
  return derive(tree, lang, tr, false)
}

export function deriveBilingualTree(
  tree: DocumentTree,
  lang: string,
  tr: Translations,
): DocumentTree {
  return derive(tree, lang, tr, true)
}
