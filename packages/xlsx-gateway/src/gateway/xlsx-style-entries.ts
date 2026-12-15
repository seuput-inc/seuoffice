import { callGateway } from './gateway-wasm'
/// The `<tag>` elements a core-only consumer reads from a section, in index
/// order — what the sidecar reports and what ids in the workbook point at.
export function resolvedStyleEntries(sectionInner: string, tag: string): string[] {
  return callGateway('styleEntries', [sectionInner, tag])
}
