// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { readPasteSpecialSource } from '../src/renderer/paste-special'

function source(html: string) {
  vi.stubGlobal('navigator', {
    clipboard: {
      read: async () => [
        { types: ['text/html'], getType: async () => ({ text: async () => html }) },
      ],
    },
  })
  const cache = {
    getLastCopyId: () => 'earlier',
    get: () => ({ unitId: 'a', subUnitId: 'b', range: { rows: [0], cols: [0] } }),
  }
  return readPasteSpecialSource({
    univer: { __getInjector: () => ({ get: () => ({ _copyContentCache: cache }) }) },
  } as never)
}

describe('HTML-only Paste Special', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('uses the current table with cell line breaks and spans even after an internal copy', async () => {
    const table =
      '<table><tr><td rowspan="2">a<br>b</td><td colspan="2">&lt;name&gt;</td></tr><tr><td>1</td><td>2</td></tr></table>'
    await expect(source(table)).resolves.toEqual({
      kind: 'text',
      rows: [
        ['a\nb', '<name>', ''],
        ['', '1', '2'],
      ],
    })
  })

  it('keeps a withheld marker from another workbook on the parsed source', async () => {
    const table = '<table data-gx-withheld="1"><tr><td>hidden</td></tr></table>'
    await expect(source(table)).resolves.toMatchObject({ kind: 'text', withheld: true })
  })
})
