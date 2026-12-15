/**
 * Bold and italic on a plain-text range of a notation tree, toggled by the
 * Rust engine (crates/epub-engine `marks`).
 */
import { callEpub } from './engine'
import type { NotationNode } from './notation'

type MarkName = 'b' | 'i'

/**
 * Toggles bold (`b`) or italic (`i`) on the plain-text range `[start, end)`.
 * If every character in range already has the mark it is removed there,
 * otherwise it is added. Returns null when the range holds no character.
 */
export function toggleMarkInTree(
  tree: readonly NotationNode[],
  mark: MarkName,
  start: number,
  end: number,
): NotationNode[] | null {
  return callEpub('toggleMarkInTree', [tree, mark, start, end])
}
