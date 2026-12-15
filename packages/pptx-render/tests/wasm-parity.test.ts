import { readFileSync } from 'node:fs'
import { openPptx } from '@seuoffice/pptx-engine'
import { expect, it } from 'vitest'
import { buildRenderSlide } from '../src'
import { buildRenderSlide as reference } from '../../../tools/pptx-diff/reference/render'
import { GATE_METRICS } from '../../../tools/pptx-diff/parity/gate-host'

it.each(['01_standard_business', '05_unicode_cjk_emoji', '06_corpus_gaps'])(
  'matches the original render tree for every slide of %s',
  async (name) => {
    const file = new URL(`../../pptx-engine/tests/fixtures/${name}.pptx`, import.meta.url)
    const { deck } = await openPptx(readFileSync(file))
    expect(deck.slides.length).toBeGreaterThan(0)
    for (const [i, slide] of deck.slides.entries()) {
      for (const options of [
        { fitWidthPx: 1280 },
        {
          fitWidthPx: 753,
          slideNo: i + 1,
          metrics: GATE_METRICS,
          media: (ref: string) => 'image:' + ref,
        },
      ]) {
        const expected = reference(slide, deck.size, options)
        const got = buildRenderSlide(slide, deck.size, options)
        expect(got, `slide ${i + 1} at ${options.fitWidthPx}px`).toEqual(expected)
      }
    }
  },
)
