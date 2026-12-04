import { afterEach, describe, expect, it, vi } from 'vitest'

const notices: unknown[] = []
vi.mock('../src/renderer/toast-bus', () => ({
  showNotice: (notice: unknown) => notices.push(notice),
  showToast: () => {
    throw new Error('a failed save must not use the transient toast')
  },
}))

const { localizeSaveError, reportSaveFailure } = await import('../src/renderer/save-actions')

const ENGINE = 'xl/drawings/drawing1.xml is too large to rewrite — rows/columns cannot shift here.'

describe('reportSaveFailure', () => {
  afterEach(() => {
    notices.length = 0
    vi.restoreAllMocks()
  })

  it('keeps a localized failure on screen as an error with the engine words to copy and in the console', () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
    const text = localizeSaveError(ENGINE)!
    reportSaveFailure(text, ENGINE, false)
    expect(notices).toEqual([{ text, copy: `${text}\n\n${ENGINE}`, tone: 'error' }])
    expect(logged).toHaveBeenCalledWith('[sheets] save failed:', ENGINE)
  })

  it('copies a verbatim failure once', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    reportSaveFailure('Relationship rId9 not found.', 'Relationship rId9 not found.', false)
    expect(notices).toEqual([
      {
        text: 'Relationship rId9 not found.',
        copy: 'Relationship rId9 not found.',
        tone: 'error',
      },
    ])
  })

  it('logs but shows nothing for a quiet save', () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
    reportSaveFailure('Save failed.', ENGINE, true)
    expect(notices).toEqual([])
    expect(logged).toHaveBeenCalledWith('[sheets] save failed:', ENGINE)
  })
})
