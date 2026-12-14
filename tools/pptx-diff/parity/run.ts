// Dumps the parity cases of one module of the render layer, as the frozen
// TypeScript answers them, for crates/pptx-render/tests/parity.rs:
//
//   npx tsx tools/pptx-diff/parity/run.ts <module> [<module>...]
//
// `<module>` names tools/pptx-diff/parity/<module>.ts, which exports
// `cases(): ParityCase[] | Promise<ParityCase[]>`. Each case becomes one line
// of tools/pptx-diff/out/parity/<module>.jsonl: `{ fn, args, media?, out }`,
// or `{ fn, args, media?, throws: true }` where the TypeScript threw.
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { ParityCase } from './gate-host'

const here = dirname(fileURLToPath(import.meta.url))
const outDir = resolve(here, '../out/parity')

/** What `JSON.stringify` writes, with a Map as its entries and a Set as its values. */
function wire(value: unknown): unknown {
  const text = JSON.stringify(value === undefined ? null : value, (_key, inner: unknown) => {
    if (inner instanceof Map) return [...inner.entries()]
    if (inner instanceof Set) return [...inner]
    if (inner instanceof Uint8Array) return { $bytes: Buffer.from(inner).toString('base64') }
    return inner
  })
  return JSON.parse(text ?? 'null')
}

const modules = process.argv.slice(2)
if (modules.length === 0) {
  console.error('usage: tsx tools/pptx-diff/parity/run.ts <module> [<module>...]')
  process.exit(2)
}
mkdirSync(outDir, { recursive: true })
for (const name of modules) {
  const mod = (await import(resolve(here, `${name}.ts`))) as {
    cases(): ParityCase[] | Promise<ParityCase[]>
  }
  const cases = await mod.cases()
  const lines: string[] = []
  const byFn = new Map<string, { calls: number; distinct: Set<string> }>()
  for (const c of cases) {
    let line: Record<string, unknown>
    try {
      const out = wire(c.run())
      line = { fn: c.fn, args: wire(c.args), ...(c.media ? { media: c.media } : {}), out }
    } catch {
      line = { fn: c.fn, args: wire(c.args), ...(c.media ? { media: c.media } : {}), throws: true }
    }
    const text = JSON.stringify(line)
    lines.push(text)
    const seen = byFn.get(c.fn) ?? { calls: 0, distinct: new Set<string>() }
    seen.calls += 1
    seen.distinct.add(JSON.stringify(line.out ?? '$throws'))
    byFn.set(c.fn, seen)
  }
  writeFileSync(resolve(outDir, `${name}.jsonl`), lines.join('\n') + '\n')
  console.log(`${name}: ${cases.length} cases -> tools/pptx-diff/out/parity/${name}.jsonl`)
  for (const [fn, seen] of [...byFn].sort()) {
    const flag = seen.distinct.size < 2 ? '  <- one result only' : ''
    console.log(`  ${fn}: ${seen.calls} calls, ${seen.distinct.size} distinct results${flag}`)
  }
}
