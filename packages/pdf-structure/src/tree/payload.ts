import type { DocumentTree } from './types'

// Carry only an index through JSON. Original image buffers stay owned by the caller.
export class TreePayload {
  private images: Uint8Array[] = []
  add(bytes: Uint8Array): number {
    return this.images.push(bytes) - 1
  }
  encode(tree: DocumentTree) {
    return {
      ...tree,
      blocks: tree.blocks.map((b) =>
        b.kind === 'image' || b.kind === 'pageImage' ? { ...b, data: this.add(b.data) } : b,
      ),
    }
  }
  restore(tree: DocumentTree): DocumentTree {
    for (const b of tree.blocks) {
      if (b.kind !== 'image' && b.kind !== 'pageImage') continue
      const data = this.images[Number(b.data)]
      if (!data) throw new Error('invalid PDF tree image index')
      b.data = data
    }
    return tree
  }
}
