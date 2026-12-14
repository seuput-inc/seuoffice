/**
 * The paragraph diff of Review > Compare, computed by the engine
 * (crates/docx-engine/src/paragraph_diff.rs). It has no TypeScript reference:
 * it was written in Rust first, and its tests compare it with the full-table
 * algorithm the side panel used before.
 */
import { invoke } from './engine'

/** what one entry says: "same" and "changed" take a paragraph of each side */
export type ParagraphDiffKind = 'same' | 'removed' | 'added' | 'changed'

/** `count` consecutive entries of one kind, never empty */
export interface ParagraphDiffRun {
  kind: ParagraphDiffKind
  count: number
}

/**
 * The entries of the comparison of two paragraph lists, each paragraph as an
 * integer id (equal ids are equal paragraphs), as runs that take the
 * paragraphs of both sides in order.
 */
export function paragraphDiff(
  left: readonly number[],
  right: readonly number[],
): ParagraphDiffRun[] {
  return invoke('paragraphDiff', [left, right]) as ParagraphDiffRun[]
}
