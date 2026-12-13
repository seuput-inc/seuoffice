import { CellModeEnum, CellValueType } from '@univerjs/core'
import { describe, expect, it } from 'vitest'

import {
  clipboardField,
  generateWithCapturedMatrix,
  installClipboardPaste,
  pasteFromRibbon,
  type ClipboardPaste,
  plainTextFromCells,
} from '../src/renderer/clipboard-tsv'

describe('clipboard TSV serialization', () => {
  it('booleans copy as TRUE/FALSE, not 1/0', () => {
    expect(clipboardField({ v: 1, t: CellValueType.BOOLEAN })).toBe('TRUE')
    expect(clipboardField({ v: 0, t: CellValueType.BOOLEAN })).toBe('FALSE')
  })

  it('serializes empty booleans as empty, not FALSE or TRUE', () => {
    expect(clipboardField({ v: null, t: CellValueType.BOOLEAN })).toBe('')
    expect(clipboardField({ v: undefined, t: CellValueType.BOOLEAN })).toBe('')
    expect(clipboardField({ v: '', t: CellValueType.BOOLEAN })).toBe('')
  })

  it('prefers the formatted display text', () => {
    expect(clipboardField({ v: 44614, displayV: '2/22/2022' })).toBe('2/22/2022')
  })

  it('quotes fields with embedded newlines and normalizes \\r to \\n', () => {
    expect(clipboardField({ v: 'greater \r\rthan' })).toBe('"greater \n\nthan"')
    expect(clipboardField({ v: 'a\r\rb' })).toBe('"a\n\nb"')
    expect(clipboardField({ v: 'a\r\nb' })).toBe('"a\nb"')
    expect(clipboardField({ v: 'a\tb' })).toBe('"a\tb"')
    expect(clipboardField({ v: 'say "hi"' })).toBe('"say ""hi"""')
    expect(clipboardField({ v: 'plain' })).toBe('plain')
  })

  it('keeps significant trailing newlines (quoted) instead of stripping them', () => {
    expect(clipboardField({ v: 'a\n' })).toBe('"a\n"')
    expect(clipboardField({ v: 'a\r\n' })).toBe('"a\n"')
    expect(clipboardField({ v: 'plain' })).toBe('plain')
  })

  it('assembles rows with empty fields for missing cells (no column drift)', () => {
    const cells: Record<string, { v: string }> = { '0:0': { v: 'a' }, '0:2': { v: 'c' } }
    const plain = plainTextFromCells([0, 1], [0, 1, 2], (row, column) => cells[`${row}:${column}`])
    expect(plain).toBe('a\t\tc\n\t\t')
  })
})

describe('copy matrix reuse', () => {
  class FakeSheet {
    reads = 0
    getMatrixWithMergedCells(
      row: number,
      column: number,
      endRow: number,
      endColumn: number,
      _mode?: CellModeEnum,
    ) {
      this.reads += 1
      return {
        getValue: (r: number, c: number) => ({
          v: `${r}:${c}`,
          area: [row, column, endRow, endColumn],
        }),
      }
    }
  }
  const area = { startRow: 2, endRow: 5, startColumn: 1, endColumn: 3 }

  it('hands back the matrix the copy read in both-value mode', () => {
    const sheet = new FakeSheet()
    const { result, matrix } = generateWithCapturedMatrix(
      sheet,
      () => {
        sheet.getMatrixWithMergedCells(2, 1, 5, 3, CellModeEnum.Both)
        return 'content'
      },
      () => area,
    )
    expect(result).toBe('content')
    expect(matrix?.getValue(4, 2)).toMatchObject({ v: '4:2' })
    expect(sheet.reads).toBe(1)
    // the recorder is gone: the prototype method answers again
    expect(Object.prototype.hasOwnProperty.call(sheet, 'getMatrixWithMergedCells')).toBe(false)
  })

  it('declines a recording that is not in both-value mode or does not cover the copy', () => {
    const raw = new FakeSheet()
    expect(
      generateWithCapturedMatrix(
        raw,
        () => raw.getMatrixWithMergedCells(2, 1, 5, 3, CellModeEnum.Raw),
        () => area,
      ).matrix,
    ).toBeNull()
    const narrow = new FakeSheet()
    expect(
      generateWithCapturedMatrix(
        narrow,
        () => narrow.getMatrixWithMergedCells(3, 1, 5, 3, CellModeEnum.Both),
        () => area,
      ).matrix,
    ).toBeNull()
    const none = new FakeSheet()
    expect(
      generateWithCapturedMatrix(
        none,
        () => null,
        () => null,
      ).matrix,
    ).toBeNull()
  })

  it('removes the recorder even when the copy throws', () => {
    const sheet = new FakeSheet()
    expect(() =>
      generateWithCapturedMatrix(
        sheet,
        () => {
          throw new Error('boom')
        },
        () => area,
      ),
    ).toThrow('boom')
    expect(Object.prototype.hasOwnProperty.call(sheet, 'getMatrixWithMergedCells')).toBe(false)
  })
})

describe('clipboard interop through WASM', () => {
  it('routes a ribbon table through the guarded grid paste even when the button has focus', async () => {
    const html = '<table data-gx-withheld="1"><tr><td>html</td><td>other</td></tr></table>'
    const item = {
      types: ['text/plain', 'text/html', 'image/png'],
      getType: async (mime: string) => new Blob([mime === 'text/html' ? html : 'fallback']),
    }
    const { service, pasted } = setup()
    await pasteFromRibbon(
      async () => [item],
      async (_id, params) => service.legacyPaste(params?.htmlContent, params?.textContent),
    )
    expect(pasted).toEqual([html])
  })

  it('keeps the boundaries of a plain-text ribbon paste containing a multiline cell', async () => {
    const { service, pasted } = setup()
    await pasteFromRibbon(
      async () => [{ types: ['text/plain'], getType: async () => new Blob(['"one\ntwo"\tother']) }],
      async (_id, params) => service.legacyPaste(params?.htmlContent, params?.textContent),
    )
    expect(pasted).toEqual(['<table><tr><td>one<br>two</td><td>other</td></tr></table>'])
  })

  it('keeps picture-only pastes and denied reads on the native clipboard path', async () => {
    const commands: string[] = []
    const execute = async (id: string) => {
      commands.push(id)
    }
    await pasteFromRibbon(
      async () => [{ types: ['image/png'], getType: async () => new Blob() }],
      execute,
    )
    await pasteFromRibbon(async () => [], execute)
    expect(commands).toEqual(['univer.command.paste', 'univer.command.paste'])
  })

  function setup() {
    const pasted: string[] = []
    const lexer = {
      moveFormulaRefOffset: (formula: string, _dx: number, _dy: number) => formula,
    }
    const service: ClipboardPaste = {
      async legacyPaste(html, text) {
        pasted.push(html || text || '')
        return true
      },
      async _pastePlainText(text) {
        pasted.push(text)
        return true
      },
      async _pasteHTML(html) {
        pasted.push(html)
        return true
      },
      _pasteUSM() {
        pasted.push(lexer.moveFormulaRefOffset('=B3+$C$4+E$6+$F7', 3, 5))
        return true
      },
    }
    // Lazy clipboard services cache the bound reader on first access.
    const denied = async (): Promise<ClipboardItem[]> => {
      throw new DOMException('Denied by embedded frame', 'NotAllowedError')
    }
    const system = new Proxy({ read: denied }, { set: () => true })
    const disposable = installClipboardPaste(service, lexer, system)
    return { service, system, disposable, pasted }
  }

  it('pastes multiline and literal HTML fields identically from a keyboard or toolbar', async () => {
    const { service, pasted } = setup()
    const text = '"one\ntwo"\t"say ""hi"""\t<a>'
    await service.legacyPaste('', text)
    await service._pastePlainText(text, 'default-paste')
    expect(pasted[0]).toBe(
      '<table><tr><td>one<br>two</td><td>say "hi"</td><td>&lt;a&gt;</td></tr></table>',
    )
    expect(pasted[1]).toBe(pasted[0])
    await service.legacyPaste('<table data-copy-id="id1"></table>', text)
    expect(pasted[2]).toBe('<table data-copy-id="id1"></table>')
  })

  it('translates only the copy, then restores the reference handling for cut', () => {
    const { service, pasted } = setup()
    service._pasteUSM({}, {}, 'default-paste', { copyType: 'COPY' })
    service._pasteUSM({}, {}, 'default-paste', { copyType: 'CUT' })
    expect(pasted).toEqual(['=E8+$C$4+H$6+$F12', '=B3+$C$4+E$6+$F7'])
  })

  it('lets the grid try the internal cache when an embedded clipboard read is denied', async () => {
    const { system, disposable } = setup()
    await expect(system.read()).resolves.toEqual([])
    disposable.dispose()
    await expect(system.read()).rejects.toMatchObject({ name: 'NotAllowedError' })
  })
})
