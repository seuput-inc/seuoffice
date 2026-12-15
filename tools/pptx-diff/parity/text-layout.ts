import { layoutText, type TextLayoutInput } from '../reference/render/text-layout'
import { HeuristicMetrics } from '../reference/render/metrics'
import { GATE_METRICS, GATE_METRICS_WIRE, type ParityCase } from './gate-host'
const samples = [
  'test this duperlongword A\u00a0B\nC\tD  ',
  'foo 국제대회・정답 입니다.',
  '(abc) مرحبا بالعالم 123',
  '1234abcdef 😅🐻‍❄️',
  'test..éß，。。，',
  'hello من ABC123 Hello..',
]

export function cases(): ParityCase[] {
  const result: ParityCase[] = []
  for (const vert of [undefined, 'vert', 'vert270', 'eaVert', 'wordArtVert'])
    for (const metrics of [new HeuristicMetrics(), GATE_METRICS])
      for (const align of ['left', 'center', 'right', 'justify'])
        for (const anchor of ['middle', 'bottom', 'top'])
          for (const [level, text] of samples.entries()) {
            const style = {
              fontFamily: 'Xabc',
              fontSize: 12.75,
              underline: true,
              bold: false,
              italic: true,
              letterSpacing: 0.425,
              eaLang: level === 1 ? 'ko' : 'ja',
              fontScriptHint: 'ja',
              color: '#113355ff',
            }
            const input = {
              body: {
                anchor,
                anchorCtr: level === 3,
                vert,
                autofit: level % 2 ? 'shrink' : 'none',
                wrap: true,
                numCol: level === 1 ? 2 : 1,
                spcCol: 23,
                paragraphs: [
                  {
                    align,
                    marL: 13590,
                    marR: 30920,
                    indent: -192331,
                    level,
                    bullet: { type: 'number', numType: 'arabicPeriod', startAt: 3 },
                    runs: [
                      {
                        text,
                        ...style,
                        shadow: { dirDeg: 45, dist: 1030, blurRad: 2190, color: '#abcdef' },
                      },
                      { text: ' Test abc12', fontFamily: 'Arial', fontSize: 12, baseline: 25 },
                    ],
                    spaceAfter: 1.2,
                    lineHeight: 102,
                    latinLnBrk: level === 0,
                  },
                  { runs: [] },
                  {
                    align,
                    spaceBefore: 2.5,
                    runs: [{ ...style, text: 'stacking test', cap: 'small' }],
                  },
                ],
              },
              metrics: metrics === GATE_METRICS ? GATE_METRICS_WIRE : undefined,
              boxWidthPx: 105.5,
              boxHeightPx: 85.3,
              vp: { scale: 0.832 },
            }
            result.push({
              fn: 'layoutText',
              args: [input],
              run: () => layoutText({ ...input, metrics } as TextLayoutInput),
            })
          }
  return result
}
