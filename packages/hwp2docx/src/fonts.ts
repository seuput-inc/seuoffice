import { request } from './package'
export type FontClass = 'serif' | 'sans' | 'mono'

export interface FontHint {
  name: string
  cls: FontClass
  /** a face with Hangul glyphs (charset 81) rather than a Latin-only face */
  hangul: boolean
}
export function classifyFont(name: string): FontHint {
  return request('font', name)
}
