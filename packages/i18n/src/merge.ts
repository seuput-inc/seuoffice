import type { Lang, LangDicts } from './index'

const UI_LANGS: readonly Lang[] = ['en', 'ko']

/** Merge two string-record types where keys from B override keys from A. */
export type MergeDict<A extends Record<string, string>, B extends Record<string, string>> = {
  [K in keyof A | keyof B]: K extends keyof B ? B[K] : K extends keyof A ? A[K] : never
}

/** Extract the string literal key union of a LangDicts dictionary. */
export type DictKeys<T> = T extends LangDicts<infer D> ? keyof D & string : never

/**
 * Merge per-language dictionaries left-to-right so app-specific dictionaries
 * cleanly layer on top of shared base dictionaries without losing strict key
 * autocomplete or per-language completeness checks.
 *
 * Later arguments override earlier ones on key collisions in every UI language.
 * Input dictionaries are never mutated.
 */
export function mergeAppStrings<
  D1 extends Record<string, string>,
  D2 extends Record<string, string>,
>(d1: LangDicts<D1>, d2: LangDicts<D2>): LangDicts<MergeDict<D1, D2>>
export function mergeAppStrings<
  D1 extends Record<string, string>,
  D2 extends Record<string, string>,
  D3 extends Record<string, string>,
>(
  d1: LangDicts<D1>,
  d2: LangDicts<D2>,
  d3: LangDicts<D3>,
): LangDicts<MergeDict<MergeDict<D1, D2>, D3>>
export function mergeAppStrings<
  D1 extends Record<string, string>,
  D2 extends Record<string, string>,
  D3 extends Record<string, string>,
  D4 extends Record<string, string>,
>(
  d1: LangDicts<D1>,
  d2: LangDicts<D2>,
  d3: LangDicts<D3>,
  d4: LangDicts<D4>,
): LangDicts<MergeDict<MergeDict<MergeDict<D1, D2>, D3>, D4>>
export function mergeAppStrings<
  D1 extends Record<string, string>,
  D2 extends Record<string, string>,
  D3 extends Record<string, string>,
  D4 extends Record<string, string>,
  D5 extends Record<string, string>,
>(
  d1: LangDicts<D1>,
  d2: LangDicts<D2>,
  d3: LangDicts<D3>,
  d4: LangDicts<D4>,
  d5: LangDicts<D5>,
): LangDicts<MergeDict<MergeDict<MergeDict<MergeDict<D1, D2>, D3>, D4>, D5>>
export function mergeAppStrings<
  D1 extends Record<string, string>,
  D2 extends Record<string, string>,
  D3 extends Record<string, string>,
  D4 extends Record<string, string>,
  D5 extends Record<string, string>,
  D6 extends Record<string, string>,
>(
  d1: LangDicts<D1>,
  d2: LangDicts<D2>,
  d3: LangDicts<D3>,
  d4: LangDicts<D4>,
  d5: LangDicts<D5>,
  d6: LangDicts<D6>,
): LangDicts<MergeDict<MergeDict<MergeDict<MergeDict<MergeDict<D1, D2>, D3>, D4>, D5>, D6>>
export function mergeAppStrings<
  D1 extends Record<string, string>,
  D2 extends Record<string, string>,
  D3 extends Record<string, string>,
  D4 extends Record<string, string>,
  D5 extends Record<string, string>,
  D6 extends Record<string, string>,
  D7 extends Record<string, string>,
>(
  d1: LangDicts<D1>,
  d2: LangDicts<D2>,
  d3: LangDicts<D3>,
  d4: LangDicts<D4>,
  d5: LangDicts<D5>,
  d6: LangDicts<D6>,
  d7: LangDicts<D7>,
): LangDicts<
  MergeDict<MergeDict<MergeDict<MergeDict<MergeDict<MergeDict<D1, D2>, D3>, D4>, D5>, D6>, D7>
>
export function mergeAppStrings<
  D1 extends Record<string, string>,
  D2 extends Record<string, string>,
  D3 extends Record<string, string>,
  D4 extends Record<string, string>,
  D5 extends Record<string, string>,
  D6 extends Record<string, string>,
  D7 extends Record<string, string>,
  D8 extends Record<string, string>,
>(
  d1: LangDicts<D1>,
  d2: LangDicts<D2>,
  d3: LangDicts<D3>,
  d4: LangDicts<D4>,
  d5: LangDicts<D5>,
  d6: LangDicts<D6>,
  d7: LangDicts<D7>,
  d8: LangDicts<D8>,
): LangDicts<
  MergeDict<
    MergeDict<MergeDict<MergeDict<MergeDict<MergeDict<MergeDict<D1, D2>, D3>, D4>, D5>, D6>, D7>,
    D8
  >
>
export function mergeAppStrings(
  ...dicts: readonly LangDicts<Record<string, string>>[]
): LangDicts<Record<string, string>>
export function mergeAppStrings(
  ...dicts: readonly LangDicts<Record<string, string>>[]
): LangDicts<Record<string, string>> {
  const result = {} as Record<Lang, Record<string, string>>
  for (const lang of UI_LANGS) {
    const merged: Record<string, string> = {}
    for (const dict of dicts) {
      Object.assign(merged, dict[lang])
    }
    result[lang] = merged
  }
  return result as LangDicts<Record<string, string>>
}
