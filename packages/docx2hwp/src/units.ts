import { convertOffice } from '@seuoffice/engine-wasm/converters'

declare const unit: unique symbol
export type HwpUnit = number & { readonly [unit]: 'hwp' }
export type ParaUnit = number & { readonly [unit]: 'para' }
export type Rgb = string & { readonly [unit]: 'rgb' }

// The single-value interface exercises the same Rust conversions as a full plan.
function convert(unit: string, a?: number | string, b?: number | string): unknown {
  const input = new TextEncoder().encode(JSON.stringify({ unit, a, b }))
  return JSON.parse(new TextDecoder().decode(convertOffice('docx', input)))
}
export const hwpFromTwips = (twips: number) => convert('twips', twips) as HwpUnit
export const paraFromTwips = (twips: number) => convert('para', twips) as ParaUnit
export const hwpFromHalfPoints = (points: number) => convert('half', points) as HwpUnit
export const hwpFromPx = (px: number) => convert('px', px) as HwpUnit
export const percentFromAutoLine = (raw: number) => convert('line', raw) as number
export const spacingPercent = (value: number, size: number) =>
  convert('spacing', value, size) as number
export const ratioPercent = (value?: number) => convert('ratio', value) as number
export const rgbOf = (hex: string | undefined, fallback: '#000000' | '#ffffff') =>
  convert('rgb', hex, fallback) as Rgb
export const fillOf = (hex?: string) => convert('fill', hex) as Rgb | null
export const highlightOf = (name?: string) => convert('highlight', name) as Rgb | null
