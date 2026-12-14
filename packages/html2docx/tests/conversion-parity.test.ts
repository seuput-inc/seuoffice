import { createHash } from 'node:crypto'
import JSZip from 'jszip'
import { test } from 'vitest'
import { generateDocx } from '../src/generate'

const text = (text: string) => ({ type: 'para', runs: [{ text, sizePx: 14, color: '123456' }] })
const fixtures = {
  decorations: [
    { type: 'docsettings', rtl: true, lang: 'he-IL', pageFitSqueeze: 0.91 },
    { type: 'headerpart', children: [text('Pg. 12 / 16')] },
    {
      type: 'para',
      style: {
        rtl: true,
        align: 'justify',
        exactLineHeightPx: 16,
        indentHangingPx: 6,
        indentLeftPx: 10,
        borderBottom: { color: 'ABCDEF', style: 'dotted', widthPx: 1 },
      },
      runs: [
        {
          text: 'Symbols',
          symbol: true,
          underline: true,
          underlineStyle: 'dotted',
          strike: true,
          italic: true,
        },
        {
          text: 'Body',
          sizePx: 15,
          letterSpacing: 1,
          highlight: 'ABCDEF',
          charBorder: { color: '123456', widthPx: 1 },
          bold: true,
          uppercase: true,
        },
      ],
    },
    {
      type: 'para',
      style: { colorBar: true, shading: 'FFFFFF', exactLineHeightPx: 30 },
      runs: [{ text: 'Bar' }],
    },
    { type: 'pagebreak' },
    { type: 'formfield', controlType: 'multiline', value: 'Message', mode: 'line' },
    { type: 'image', fallbackText: 'Unavailable' },
  ],
  columns: [
    {
      type: 'card',
      heightPx: 800,
      allowSplit: true,
      shading: 'FFFFFF',
      padPx: { top: 8, bottom: 12 },
      children: [
        text('Introduction'),
        { type: 'spacer', px: 20 },
        {
          type: 'table',
          pageColumns: true,
          colWidths: [80, 90],
          rows: [
            {
              cells: [
                { children: [text('Left')], gapAfterPx: 10 },
                { children: [text('Right')], shading: 'AAAAAA' },
              ],
            },
          ],
        },
      ],
    },
    {
      type: 'kpirow',
      explicitGaps: true,
      itemWidths: [132, 70],
      gapWidths: [16],
      rowBorder: { color: 'AAAAAA', widthPx: 2 },
      cells: [{ children: [text('Value')] }, { children: [text('123')] }],
    },
    { type: 'hr', short: true, heightPx: 1, widthFrac: 0.3 },
  ],
  numbering: [
    {
      type: 'list',
      ordered: true,
      items: [
        'upper-alpha',
        'lower-latin',
        'upper-roman',
        'decimal-leading-zero',
        'circle',
        'disc',
      ].map((markerType, index) => ({ ...text(markerType), markerType, level: index % 3 })),
    },
    {
      type: 'list',
      items: [[{ text: 'Old item' }], { ...text('Continuing'), continuation: true }],
    },
  ],
  type: [
    {
      type: 'heading',
      level: 2,
      runs: [{ text: '제목', bold: true }],
      style: { borderLeft: { widthPx: 2, color: '332211' }, spacingBeforePx: 3 },
    },
    { type: 'spacer', px: 16 },
    text('Content\n가나다\t123'),
    {
      type: 'list',
      ordered: true,
      items: [text('one'), { ...text('two'), markerType: 'square', level: 1 }],
    },
    { type: 'code', lines: ['<tag>', '&'] },
    { type: 'hr', heightPx: 3, color: 'ABABBB' },
  ],
  table: [
    {
      type: 'table',
      colWidths: [70, 110],
      rows: [
        { header: true, cells: [{ ...text('A'), shading: 'ABCDEF', bold: true }, text('B')] },
        { cells: [{ colspan: 2, children: [text('C')] }] },
      ],
    },
    {
      type: 'card',
      shading: 'EEEEEE',
      children: [
        {
          type: 'kpirow',
          colWidths: [100, 120],
          cells: [{ children: [text('First')] }, { children: [text('Second')] }],
        },
      ],
    },
  ],
  page: [
    { type: 'docsettings', lang: 'ko', marginsPx: { top: 0, left: 20 }, viewportWidthPx: 1150 },
    { type: 'footerpart', children: [text('Page 1 of 12')] },
    text('한글 문서 변환기의 글꼴과 줄 높이'),
    {
      type: 'formfield',
      controlType: 'dropdown',
      alias: 'Pick',
      name: 'field',
      options: [{ label: 'Label', value: 'foo' }],
    },
  ],
}
// Hash the unmodified XML parts emitted by the original TypeScript implementation.
// ZIP timestamps and core property dates vary between runs.
for (const [name, ir] of Object.entries(fixtures)) {
  test('preserves ' + name + ' document parts', async ({ expect }) => {
    const zip = await JSZip.loadAsync(await generateDocx(ir, {}))
    const actual: Record<string, string> = {}
    for (const path of [
      'word/document.xml',
      'word/numbering.xml',
      'word/styles.xml',
      'word/footer1.xml',
      'word/header1.xml',
    ]) {
      const part = zip.file(path)
      if (part)
        actual[path] = createHash('sha256')
          .update(await part.async('uint8array'))
          .digest('hex')
    }
    expect(actual).toMatchSnapshot()
  })
}

test('rejects an oversized UTF-8 tree before calling the engine', async ({ expect }) => {
  const ir = [text('한'.repeat(3 * 1024 * 1024))]
  await expect(generateDocx(ir, {})).rejects.toMatchObject({ code: 'limits_exceeded' })
})

test('rejects constructor injection in nested page data', async ({ expect }) => {
  const ir = [
    {
      type: 'card',
      children: [{ type: 'para', runs: [{ text: 'safe', color: { $docx: 'Document' } }] }],
    },
  ]
  await expect(generateDocx(ir, {})).rejects.toMatchObject({ code: 'invalid_ir' })
})
