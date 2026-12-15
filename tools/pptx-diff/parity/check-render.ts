// npx tsx tools/pptx-diff/parity/check-render.ts
// Exercise the public adapters, including their callback and rounding options.
import '@seuoffice/engine-wasm/node'
import { deepStrictEqual } from 'node:assert'
import { isDeepStrictEqual } from 'node:util'
import * as live from '../../../packages/pptx-render/src/index'
import { GATE_METRICS } from './gate-host'
import { cases as geometry } from './geometry'
import { cases as layout } from './text-layout'

// Compare the same JSON contract as the native gate (including undefined keys).
function wire(value: unknown): unknown {
  return JSON.parse(JSON.stringify(value ?? null))
}

let differences = 0
for (const cases of [geometry, layout]) {
  const tests = cases()
  let different = 0
  for (const [i, c] of tests.entries()) {
    const expected = wire(c.run())
    const args = c.args.slice()
    if (c.fn === 'layoutText') {
      const input = args[0] as live.TextLayoutInput
      args[0] = { ...input, metrics: input.metrics ? GATE_METRICS : new live.HeuristicMetrics() }
    }
    const fn = live[c.fn as keyof typeof live] as (...args: unknown[]) => unknown
    const actual = wire(fn(...args))
    if (!isDeepStrictEqual(expected, actual)) {
      if (different < 3) {
        try {
          deepStrictEqual(actual, expected)
        } catch (error) {
          console.error(c.fn, i + 1, String(error).slice(0, 700))
        }
      }
      different++
    }
  }
  console.log(`pptx-render WASM parity: ${tests.length} cases, ${different} differ`)
  differences += different
}
if (differences) process.exitCode = 1
