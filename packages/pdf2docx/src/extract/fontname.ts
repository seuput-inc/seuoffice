import { convert } from '../convert'
export const SUBSET_PREFIX = /^[A-Z]{6}\+/
export type PsNameWeight = 'bold' | 'regular' | null
export function weightFromPsName(psName: string): PsNameWeight {
  return convert('extract.weight', psName)
}
export function italicFromPsName(psName: string): boolean {
  return convert('extract.italic', psName)
}
export function stripTrailingStyleWords(family: string): string {
  return convert('extract.strip', family)
}
export function familyFromPsName(psName: string): string {
  return convert('extract.family', psName)
}
