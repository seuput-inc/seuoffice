import { describe, expect, it } from 'vitest'

import {
  fitPictureFrame,
  htmlIsFromExcel,
  pickTransferImage,
  pictureFileProblem,
  pointInRect,
  transferHasImage,
  type TransferItemLike,
  type TransferLike,
} from '../src/renderer/picture-paste'

function imageItem(type = 'image/png', withFile = true): TransferItemLike {
  const file = withFile ? ({ name: 'image.png', type, size: 10 } as unknown as File) : null
  return { kind: 'file', type, getAsFile: () => file }
}

function stringItem(type: string): TransferItemLike {
  return { kind: 'string', type, getAsFile: () => null }
}

function transfer(items: TransferItemLike[], data: Record<string, string> = {}): TransferLike {
  return { items, getData: (format) => data[format] ?? '' }
}

describe('pickTransferImage', () => {
  it('pastes a web spreadsheet range as cells even when a bitmap accompanies the table', () => {
    const data = transfer([stringItem('text/plain'), stringItem('text/html'), imageItem()], {
      'text/plain': 'a\tb',
      'text/html':
        '<google-sheets-html-origin><table><tr><td>a</td><td>b</td></tr></table></google-sheets-html-origin>',
    })
    expect(pickTransferImage(data, 'paste')).toBeNull()
  })
  it('takes a bare screenshot', () => {
    const file = pickTransferImage(transfer([imageItem()]))
    expect(file?.type).toBe('image/png')
  })

  it('takes a browser "Copy image" (bitmap plus an <img> fragment)', () => {
    const data = transfer([stringItem('text/html'), imageItem()], {
      'text/html': '<meta charset="utf-8"><img src="https://example.test/a.png" alt="a">',
    })
    expect(pickTransferImage(data)).not.toBeNull()
  })

  it('leaves an Excel copy (its markup plus a rendered bitmap) to the cell paste', () => {
    const data = transfer([stringItem('text/plain'), stringItem('text/html'), imageItem()], {
      'text/plain': '1\t2\n3\t4',
      'text/html':
        '<table xmlns:x="urn:schemas-microsoft-com:office:excel"><tr><td class="xl1">1</td></tr></table>',
    })
    expect(pickTransferImage(data)).toBeNull()
  })

  // A range copied in this editor carries a picture of the cells next to its
  // own table markup (copy-picture.ts), and that markup has no Excel marker.
  // Claiming the picture would float a bitmap where the cells should paste.
  // The markup is what a paste reads back, not what the copy wrote: the
  // clipboard hands it over inside a document or behind a charset tag.
  it.each([
    ['as written', ''],
    ['inside the document the clipboard write wraps it in', '<html><head></head><body>'],
    ["behind the pasteboard's charset tag", "<meta charset='utf-8'>"],
  ])("leaves this editor's own range copy to the cell paste (%s)", (_name, prefix) => {
    const data = transfer([stringItem('text/plain'), stringItem('text/html'), imageItem()], {
      'text/plain': 'a\tb\tc',
      'text/html':
        prefix +
        '<google-sheets-html-origin><table data-copy-id="copy-1" xmlns="http://www.w3.org/1999/xhtml" cellspacing="0" cellpadding="0" dir="ltr" style="table-layout:fixed">' +
        '<colgroup><col width="88" /><col width="88" /><col width="88" /></colgroup>\n' +
        '<tbody><tr style="height: 24px;"><td>a</td><td>b</td><td>c</td></tr></tbody></table>',
    })
    expect(pickTransferImage(data)).toBeNull()
  })

  it('claims a picture copied from an Office app, whose HTML carries the Office namespace', () => {
    const data = transfer([stringItem('text/html'), imageItem()], {
      'text/html':
        '<html xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:w="urn:schemas-microsoft-com:office:word"><body><img src="file:///clip_image001.png"></body></html>',
    })
    expect(pickTransferImage(data)).not.toBeNull()
  })

  it('leaves a table copied from an Office app to the cell paste', () => {
    const data = transfer([stringItem('text/html'), imageItem()], {
      'text/html':
        '<html xmlns:o="urn:schemas-microsoft-com:office:office"><body><table><tr><td>1</td></tr></table></body></html>',
    })
    expect(pickTransferImage(data)).toBeNull()
  })

  it('leaves text copied from an Office app (with its incidental bitmap) to the cell paste', () => {
    const data = transfer([stringItem('text/plain'), stringItem('text/html'), imageItem()], {
      'text/plain': 'hello',
      'text/html':
        '<html xmlns:o="urn:schemas-microsoft-com:office:office"><body><p class="MsoNormal">hello</p></body></html>',
    })
    expect(pickTransferImage(data)).toBeNull()
  })

  // The engine pastes the file of every transfer that carries one, unless the
  // HTML comes from Excel. A picture left to the engine is a drawing in its
  // own model, which the save path never sees: it is visible, and it is gone
  // after the next save (genoffice#2566).
  it('claims the bitmap of a table copy that is not from Excel', () => {
    const data = transfer([stringItem('text/plain'), stringItem('text/html'), imageItem()], {
      'text/plain': '1\t2\n3\t4',
      'text/html': '<table><tr><td>1</td><td>2</td></tr></table>',
    })
    expect(pickTransferImage(data)).not.toBeNull()
  })

  it('claims the stray bitmap of a text copy, because the engine pastes the file', () => {
    const data = transfer([stringItem('text/plain'), imageItem('image/tiff')], {
      'text/plain': 'hello',
    })
    expect(pickTransferImage(data)).not.toBeNull()
  })

  it('ignores transfers without an image file', () => {
    expect(
      pickTransferImage(transfer([stringItem('text/plain')], { 'text/plain': 'x' })),
    ).toBeNull()
    expect(pickTransferImage(transfer([]))).toBeNull()
    expect(transferHasImage(transfer([stringItem('text/html')]))).toBe(false)
  })

  it('reads the Excel markers the engine reads', () => {
    expect(
      htmlIsFromExcel('<table xmlns:x="urn:schemas-microsoft-com:office:excel"></table>'),
    ).toBe(true)
    expect(htmlIsFromExcel('<td class="xl1">a</td>')).toBe(true)
    expect(htmlIsFromExcel('<html><body>hi</body></html>')).toBe(false)
    expect(htmlIsFromExcel('')).toBe(false)
  })

  it('reports an image during drag-over even before the file is readable', () => {
    expect(transferHasImage(transfer([imageItem('image/jpeg', false)]))).toBe(true)
    expect(pickTransferImage(transfer([imageItem('image/jpeg', false)]))).toBeNull()
  })
})

describe('pictureFileProblem', () => {
  it('accepts png/jpeg/gif within 20 MB and normalises image/jpg', () => {
    expect(pictureFileProblem({ size: 1024, type: 'image/png' })).toBeNull()
    expect(pictureFileProblem({ size: 1024, type: 'image/jpg' })).toBeNull()
    expect(pictureFileProblem({ size: 20 * 1024 * 1024, type: 'image/gif' })).toBeNull()
  })

  it('rejects oversize and unsupported files', () => {
    expect(pictureFileProblem({ size: 20 * 1024 * 1024 + 1, type: 'image/png' })).toBe('too-large')
    expect(pictureFileProblem({ size: 10, type: 'image/webp' })).toBe('bad-type')
    expect(pictureFileProblem({ size: 10, type: 'image/tiff' })).toBe('bad-type')
  })
})

describe('fitPictureFrame', () => {
  it('maps natural pixels onto the 80x22 cell grid', () => {
    expect(fitPictureFrame(400, 220)).toEqual({ columns: 5, rows: 10 })
  })

  it('scales wide images down to a 480px frame', () => {
    expect(fitPictureFrame(1920, 1080)).toEqual({ columns: 6, rows: 12 })
  })

  it('clamps tiny and tall images', () => {
    expect(fitPictureFrame(1, 1)).toEqual({ columns: 2, rows: 2 })
    expect(fitPictureFrame(100, 5000)).toEqual({ columns: 2, rows: 40 })
  })
})

describe('pointInRect', () => {
  const rect = { left: 10, top: 20, right: 110, bottom: 220 }

  it('accepts points inside and on the leading edges', () => {
    expect(pointInRect(10, 20, rect)).toBe(true)
    expect(pointInRect(50, 100, rect)).toBe(true)
  })

  it('rejects points outside and on the trailing edges', () => {
    expect(pointInRect(9, 100, rect)).toBe(false)
    expect(pointInRect(110, 100, rect)).toBe(false)
    expect(pointInRect(50, 220, rect)).toBe(false)
    expect(pointInRect(50, 19, rect)).toBe(false)
  })
})
