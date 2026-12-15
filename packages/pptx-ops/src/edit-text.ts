import type { Paragraph, ParagraphFormatPatch } from '@seuoffice/pptx-engine'
import { call } from './engine'
import type { EditParagraph } from './types'

export function applyEditParagraphs(oldParas: Paragraph[], edited: EditParagraph[]): Paragraph[] {
  return call('applyEditParagraphs', [oldParas, edited])
}

/** Engine patch plus the picture-bullet source the op layer lands as a media part first. */
export type EditParagraphFormatPatch = ParagraphFormatPatch & {
  bulletImage?: { base64: string; ext: string }
}

export function collectParagraphFormatPatches(
  edited: EditParagraph[],
): Array<{ index: number; patch: EditParagraphFormatPatch }> {
  return call('collectParagraphFormatPatches', [edited])
}

export function levelsChanged(oldParas: Paragraph[], edited: EditParagraph[]): boolean {
  return call('levelsChanged', [oldParas, edited])
}

export function fontSizeDriftNote(
  oldParas: Paragraph[],
  edited: EditParagraph[],
  newParas: Paragraph[],
): string | undefined {
  return call('fontSizeDriftNote', [oldParas, edited, newParas])
}
