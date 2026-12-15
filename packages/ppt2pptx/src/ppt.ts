import { EngineError } from '@seuoffice/engine-wasm'
import { conversion } from '@seuoffice/engine-wasm/converters'
import { LEGACY_PPT_ERROR_CODES, LegacyPptError } from './errors'

export interface PptSlideText {
  /** the TextHeaderEnum of the sequence (0 title, 1 body, 2 notes, 4 other…) */
  kind: number
  text: string
}

export interface PptSlide {
  textSequences: PptSlideText[]
}

export interface PptPresentation {
  slides: PptSlide[]
  /** slide surface in master units (576 per inch) */
  slideWidth: number
  slideHeight: number
  /** what the reader left out of a damaged deck (repeated slide references) */
  warnings: string[]
}

export function callPpt<T extends object>(
  kind: 'ppt' | 'pptChain' | 'pptParse',
  document: Uint8Array,
  current?: Uint8Array | null,
) {
  try {
    return conversion<T>(kind, document, current)
  } catch (error) {
    if (error instanceof EngineError) {
      const code = LEGACY_PPT_ERROR_CODES.find((value) => value === error.code)
      if (code) throw new LegacyPptError(code, error.message || undefined)
    }
    throw error
  }
}

export function parsePptPresentation(
  document: Uint8Array,
  currentUser: Uint8Array | null,
): PptPresentation {
  return callPpt<PptPresentation>('pptParse', document, currentUser).header
}

export function buildPersistChain(document: Uint8Array, currentUser: Uint8Array | null) {
  const { header } = callPpt<{ directory: [number, number][]; docPersistId: number | null }>(
    'pptChain',
    document,
    currentUser,
  )
  return { directory: new Map(header.directory), docPersistId: header.docPersistId }
}
