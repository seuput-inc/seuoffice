import { describe, expect, it } from 'vitest'
import {
  LANGS,
  commonAiStrings,
  commonErrorStrings,
  commonMainDialogStrings,
  commonStrings,
  commonUiStrings,
  createI18n,
  defineStrings,
  mergeAppStrings,
} from '../src/index'

function extractPlaceholders(value: string): string[] {
  return [...value.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort()
}

describe('common dictionaries', () => {
  const shards = [
    ['commonUiStrings', commonUiStrings],
    ['commonAiStrings', commonAiStrings],
    ['commonErrorStrings', commonErrorStrings],
    ['commonMainDialogStrings', commonMainDialogStrings],
  ] as const

  it('have zero overlapping keys across all common shards', () => {
    const seen = new Map<string, string>()
    for (const [name, dict] of shards) {
      for (const key of Object.keys(dict.en)) {
        const prev = seen.get(key)
        expect(prev, `Key "${key}" duplicated in ${prev} and ${name}`).toBeUndefined()
        seen.set(key, name)
      }
    }
  })

  it('maintain strict en/ko key parity, non-empty values, and matching placeholders', () => {
    for (const [name, dict] of shards) {
      const enKeys = Object.keys(dict.en).sort()
      const koKeys = Object.keys(dict.ko).sort()
      expect(koKeys, `${name} key parity`).toEqual(enKeys)

      const enMap = dict.en as Record<string, string>
      const koMap = dict.ko as Record<string, string>
      for (const key of enKeys) {
        const en = enMap[key]
        const ko = koMap[key]
        expect(en.trim().length, `${name}.en.${key} empty`).toBeGreaterThan(0)
        expect(ko.trim().length, `${name}.ko.${key} empty`).toBeGreaterThan(0)
        expect(
          extractPlaceholders(ko),
          `${name}.${key} placeholders mismatch between en and ko`,
        ).toEqual(extractPlaceholders(en))
        // Ensure Korean strings are actually translated when English contains words
        const enWithoutParams = en.replace(/\{\w+\}/g, '')
        if (/[A-Za-z]{3,}/.test(enWithoutParams)) {
          expect(ko, `${name}.ko.${key} appears untranslated`).not.toBe(en)
        }
      }
    }
  })

  it('exposes combined commonStrings covering ui, ai, and error shards', () => {
    const expectedCount =
      Object.keys(commonUiStrings.en).length +
      Object.keys(commonAiStrings.en).length +
      Object.keys(commonErrorStrings.en).length
    expect(Object.keys(commonStrings.en).length).toBe(expectedCount)
    expect(Object.keys(commonStrings.ko).length).toBe(expectedCount)

    const t = createI18n(commonStrings)
    expect(t('en', 'save')).toBe('Save')
    expect(t('ko', 'save')).toBe('저장')
    expect(t('en', 'aiWorkedSteps', { n: 3 })).toBe('Worked · 3 steps')
    expect(t('ko', 'aiWorkedSteps', { n: 3 })).toBe('완료 · 3단계')
    expect(t('en', 'saveFailed', { error: 'disk full' })).toBe('Save failed: disk full')
    expect(t('ko', 'saveFailed', { error: '디스크 부족' })).toBe('저장 실패: 디스크 부족')
  })
})

describe('mergeAppStrings', () => {
  it('merges multiple shards left-to-right without mutating inputs', () => {
    const base = defineStrings({
      en: { a: 'Base A', b: 'Base B' },
      ko: { a: '기본 A', b: '기본 B' },
    })
    const override = defineStrings({
      en: { b: 'App B', c: 'App C' },
      ko: { b: '앱 B', c: '앱 C' },
    })
    const extra = defineStrings({
      en: { d: 'Extra {n}' },
      ko: { d: '추가 {n}' },
    })

    const merged = mergeAppStrings(base, override, extra)

    expect(merged.en).toEqual({ a: 'Base A', b: 'App B', c: 'App C', d: 'Extra {n}' })
    expect(merged.ko).toEqual({ a: '기본 A', b: '앱 B', c: '앱 C', d: '추가 {n}' })
    // Originals remain untouched
    expect(base.en.b).toBe('Base B')
    expect(base.ko.b).toBe('기본 B')

    const t = createI18n(merged)
    expect(t('en', 'a')).toBe('Base A')
    expect(t('ko', 'b')).toBe('앱 B')
    expect(t('ko', 'd', { n: 5 })).toBe('추가 5')
  })

  it('covers every UI language in LANGS', () => {
    const merged = mergeAppStrings(commonMainDialogStrings, {
      en: { customTitle: 'Save Diagram' },
      ko: { customTitle: '다이어그램 저장' },
    })
    for (const lang of LANGS) {
      expect(merged[lang]).toBeDefined()
      expect(Object.keys(merged[lang])).toContain('btnSave')
      expect(Object.keys(merged[lang])).toContain('customTitle')
    }
  })
})
