import { request } from './package'
import type { XmlPart } from './xml'
export interface Head {
  text: string
  autoIndent: boolean
  textOffset: { percent: boolean; value: number }
}

// The same counter is used by the converter and by callers inspecting a header.
type HeadingTables = XmlPart['headings']

export function readHeadings(root: XmlPart): HeadingTables {
  return root.headings
}
export class HeadingCounter {
  private counts: Record<string, number[]> = {}
  constructor(private readonly header: HeadingTables) {}
  next(
    kind: 'bullet' | 'number' | 'outline',
    id: string | undefined,
    level: number,
  ): Head | undefined {
    const result = request<{ counts: Record<string, number[]>; head: Head | null }>(
      'numbering',
      JSON.stringify({ ...this.header, counts: this.counts, kind: kind.toUpperCase(), id, level }),
    )
    this.counts = result.counts
    return result.head ?? undefined
  }
}
export function formatNumber(n: number, format: string): string {
  return request('numbering', JSON.stringify({ n, format }))
}
