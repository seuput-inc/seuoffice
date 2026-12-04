import { LocaleType } from '@univerjs/core'
import { afterEach, describe, expect, it, vi } from 'vitest'

import {
  applyNumfmtLocale,
  applyUniverLocale,
  appWordingLocale,
  insertRowsBelowLocale,
  numberAsTextAlertLocale,
  univerLocaleFor,
} from '../src/renderer/univer-locales'
import { setDocumentLocale } from '../src/renderer/document-locale'
import { numfmtLocaleFor } from '../src/renderer/i18n/numfmt-locale'

vi.mock('@univerjs/preset-sheets-core', () => ({
  SheetsNumfmtCellContentController: class SheetsNumfmtCellContentController {},
}))

describe('univerLocaleFor', () => {
  it('maps Korean to its Univer pack', () => {
    expect(univerLocaleFor('ko')).toBe(LocaleType.KO_KR)
  })

  it('falls back to English where Univer ships no pack', () => {
    for (const lang of ['en', 'zh', 'ja', 'ar', 'th', 'nl', 'ms', 'he', 'hi']) {
      expect(univerLocaleFor(lang)).toBeNull()
    }
  })
})

describe('numberAsTextAlertLocale', () => {
  it('replaces the "Error" titles and keeps the rest of the namespaces', async () => {
    const core = (await import('@univerjs/preset-sheets-core/locales/en-US')).default as Record<
      string,
      Record<string, unknown>
    >
    const coreUi = core['sheets-ui'] as { info: Record<string, string> }
    const patched = numberAsTextAlertLocale(core)
    const numfmt = patched['sheets-numfmt-ui'] as { info: Record<string, string> }
    const ui = patched['sheets-ui'] as { info: Record<string, string> }
    expect(numfmt.info.error).toBe('Number stored as text')
    expect(ui.info.error).toBe('Number stored as text')
    expect(numfmt.info.forceStringInfo).toMatch(/stored as text/)
    expect(ui.info.forceStringInfo).toBe(numfmt.info.forceStringInfo)
    expect(Object.keys(numfmt).length).toBe(Object.keys(core['sheets-numfmt-ui'] ?? {}).length)
    expect(Object.keys(ui).length).toBe(Object.keys(coreUi).length)
    for (const key of Object.keys(coreUi.info)) {
      expect(ui.info).toHaveProperty(key)
    }
  })

  it('localizes the title from the numfmt pack', async () => {
    const core = (await import('@univerjs/preset-sheets-core/locales/ko-KR')).default as Record<
      string,
      Record<string, unknown>
    >
    const patched = numberAsTextAlertLocale(core)
    const coreNumfmt = core['sheets-numfmt-ui'] as { info: Record<string, string> }
    const title = (patched['sheets-numfmt-ui'] as { info: Record<string, string> }).info.error
    expect(title).not.toBe(coreNumfmt.info.error)
    expect(title).toBe(coreNumfmt.info.forceStringInfo)
    expect((patched['sheets-ui'] as { info: Record<string, string> }).info.error).toBe(title)
  })
})

describe('insertRowsBelowLocale', () => {
  it('rewords the English insert-rows-after entry to "rows below"', async () => {
    const core = (await import('@univerjs/preset-sheets-core/locales/en-US')).default as Record<
      string,
      Record<string, unknown>
    >
    const patched = insertRowsBelowLocale(core)
    const rightClick = (patched['sheets-ui'] as { rightClick: Record<string, string> }).rightClick
    const coreRightClick = (core['sheets-ui'] as { rightClick: Record<string, string> }).rightClick
    expect(rightClick.insertRowsAfterSuffix).toBe('rows below')
    expect(rightClick.insertRowsAboveSuffix).toBe(coreRightClick.insertRowsAboveSuffix)
    expect(Object.keys(rightClick).length).toBe(Object.keys(coreRightClick).length)
  })

  it('composes with the number-as-text patch (both survive the shallow merge)', async () => {
    const core = (await import('@univerjs/preset-sheets-core/locales/en-US')).default as Record<
      string,
      Record<string, unknown>
    >
    const patched = insertRowsBelowLocale(numberAsTextAlertLocale(core))
    const ui = patched['sheets-ui'] as {
      info: Record<string, string>
      rightClick: Record<string, string>
    }
    expect(ui.info.error).toBe('Number stored as text')
    expect(ui.rightClick.insertRowsAfterSuffix).toBe('rows below')
  })

  it('leaves translated packs untouched', async () => {
    const core = (await import('@univerjs/preset-sheets-core/locales/ko-KR')).default as Record<
      string,
      Record<string, unknown>
    >
    const patched = insertRowsBelowLocale(core)
    expect(patched['sheets-ui']).toBe(core['sheets-ui'])
  })
})

describe('numfmt locale', () => {
  afterEach(() => setDocumentLocale('en'))

  it('maps document locales to numfmt tags, with English for Malay', () => {
    expect(numfmtLocaleFor('ko')).toBe('ko-KR')
    expect(numfmtLocaleFor('zh-TW')).toBe('zh-TW')
    expect(numfmtLocaleFor('he')).toBe('he-IL')
    expect(numfmtLocaleFor('ms')).toBe('en')
    expect(numfmtLocaleFor('not-a-language')).toBe('en')
  })

  function fakeRuntime(setNumfmtLocal: (locale: string) => void) {
    return {
      univer: {
        __getInjector: () => ({
          get: () => ({ setNumfmtLocal }),
        }),
      },
    } as never
  }

  it('passes the language documents are read for to Univer’s number-format controller', () => {
    const seen: string[] = []
    setDocumentLocale('ko')
    applyNumfmtLocale(fakeRuntime((locale) => seen.push(locale)))
    expect(seen).toEqual(['ko-KR'])
  })

  it('still localizes number formats where the UI has no such language', async () => {
    const seen: string[] = []
    setDocumentLocale('de')
    await applyUniverLocale(
      fakeRuntime((locale) => seen.push(locale)),
      'en',
    )
    expect(seen).toEqual(['de-DE'])
  })
})

describe('appWordingLocale', () => {
  const korean = async () =>
    appWordingLocale(
      (await import('@univerjs/preset-sheets-core/locales/ko-KR')).default as Record<
        string,
        Record<string, unknown>
      >,
      'ko',
    ) as Record<string, Record<string, Record<string, unknown>>>

  it('reads the insert entries once around the count', async () => {
    const rightClick = (await korean())['sheets-ui']?.rightClick as Record<string, string>
    // Univer draws "<prefix> [n] <suffix>"
    const entry = (prefix: string) => `${rightClick[prefix]} 1 ${rightClick[`${prefix}Suffix`]}`
    expect(entry('insertRowsAbove')).toBe('위에 1 행 삽입')
    expect(entry('insertRowsAfter')).toBe('아래에 1 행 삽입')
    expect(entry('insertColsLeft')).toBe('왼쪽에 1 열 삽입')
    expect(entry('insertColsRight')).toBe('오른쪽에 1 열 삽입')
  })

  it('words the status sums in the language and keeps the other status entries', async () => {
    const core = (await import('@univerjs/preset-sheets-core/locales/ko-KR')).default as Record<
      string,
      Record<string, Record<string, string>>
    >
    const statusbar = (await korean())['sheets-ui']?.statusbar as Record<string, string>
    expect(statusbar.sum).toBe('합계')
    expect(statusbar.countA).toBe('개수')
    expect(Object.keys(statusbar).sort()).toEqual(
      Object.keys(core['sheets-ui']?.statusbar ?? {}).sort(),
    )
  })

  it('says what to do about a denied clipboard without naming the grid library', async () => {
    const clipboard = (await korean()).ui?.clipboard as Record<string, Record<string, string>>
    const text = `${clipboard.authentication?.title} ${clipboard.authentication?.content}`
    expect(text).not.toMatch(/univer/i)
    expect(text).toMatch(/Ctrl\+V/)
  })
})
