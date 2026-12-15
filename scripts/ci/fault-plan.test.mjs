import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { crateGraph, ENGINES } from '../../tools/fault-reach.mjs'
import { planShards, readCosts } from '../../tools/fault-shards.mjs'
import {
  CAPS,
  COST_FILES,
  affectedFaults,
  changeMode,
  inlineFaults,
  outputs,
  plan,
  readFaults,
  shardCount,
} from './fault-plan.mjs'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..')

test('the fault tables of every runner are read with an id and an existing file each', () => {
  const faults = readFaults()
  const lists = [
    ...Object.values(faults.docx),
    faults.pptx,
    faults.odt,
    faults.fileparse,
    faults.epub,
  ]
  for (const list of lists) {
    assert.ok(list.length > 0)
    assert.equal(new Set(list.map((f) => f.id)).size, list.length, 'a fault id repeats')
    for (const { file } of list) assert.ok(existsSync(resolve(root, file)), file)
  }
})

test('an inline table ends where its own closing bracket is, not at a later one', () => {
  const source = [
    "const leaf = 'crates/x/src/'",
    'const faults = [',
    "  ['one', 'f', leaf + 'a.rs', 'x', 'y'],",
    "  ['two', 'g', 'crates/y/b.rs', 'x', 'y', 2],",
    ']',
    'const later = [',
    "  ['three', 'h', leaf + 'c.rs'],",
    ']',
    '',
  ].join('\n')
  assert.deepEqual(inlineFaults(source), [
    { id: 'one', file: 'crates/x/src/a.rs' },
    { id: 'two', file: 'crates/y/b.rs' },
  ])
})

test('the shard count follows the seconds, bounded by the cap and the fault count', () => {
  assert.equal(shardCount([], { cap: 8 }), 0)
  assert.equal(shardCount([10], { cap: 8 }), 1)
  assert.equal(shardCount([300, 300, 300], { target: 360, cap: 8 }), 3)
  assert.equal(shardCount([100, 100, 100, 100], { target: 360, cap: 8 }), 2)
  assert.equal(shardCount(Array(100).fill(300), { target: 360, cap: 8 }), 8)
  assert.equal(shardCount([5000], { target: 360, cap: 8 }), 1)
})

test('every shard of the full plan holds faults, and every fault one shard', () => {
  const faults = readFaults()
  const costs = Object.fromEntries(
    Object.entries(COST_FILES).map(([engine, path]) => [engine, readCosts(resolve(root, path))]),
  )
  const selection = {
    pptx: null,
    odt: null,
    fileparse: null,
    epub: null,
    docx: Object.fromEntries(Object.keys(faults.docx).map((catalog) => [catalog, null])),
  }
  const planned = plan({ faults, costs, selection })
  const check = (engine, list, entry) => {
    assert.ok(entry.count <= CAPS[engine])
    assert.equal(entry.only, null)
    const ids = list.map((f) => f.id)
    const { shards } = planShards(ids, costs[engine], entry.count)
    for (const shard of shards) assert.ok(shard.length > 0, `${engine}: an idle runner`)
    assert.deepEqual(shards.flat().sort(), [...ids].sort())
  }
  for (const engine of ['pptx', 'odt', 'fileparse', 'epub'])
    check(engine, faults[engine], planned[engine])
  for (const [catalog, entry] of Object.entries(planned.docx))
    check('docx', faults.docx[catalog], entry)
  const out = outputs(planned)
  const include = JSON.parse(out.pptx_matrix).include
  assert.deepEqual(
    include.map((e) => e.shard),
    [...Array(planned.pptx.count).keys()],
  )
  assert.equal(out.pptx_only, '')
  assert.equal(out.docx_only, '{}')
})

// Include an indirect dependency through pptx-engine and one unrelated engine.
const dependencies = {
  'docx-engine': ['pptx-engine', 'omml'],
  'pptx-engine': ['jscompat', 'ooxml-xml', 'ooxml-pkg', 'mtx'],
  'odt-engine': ['docx-engine'],
  'file-parse': ['saxes'],
  'epub-engine': ['saxes'],
  'office-wasm': [],
  jscompat: [],
  'ooxml-xml': [],
  'ooxml-pkg': [],
  mtx: [],
  omml: [],
  saxes: [],
}
const graph = crateGraph({
  packages: Object.keys(dependencies).map((name) => ({
    name,
    id: name,
    source: null,
    manifest_path: resolve(root, 'crates', name, 'Cargo.toml'),
  })),
  resolve: {
    nodes: Object.entries(dependencies).map(([id, deps]) => ({
      id,
      deps: deps.map((pkg) => ({ pkg, dep_kinds: [{ kind: null }] })),
    })),
  },
})
const ctx = {
  engines: { docx: ENGINES.docx, pptx: ENGINES.pptx },
  graph,
  programs: {
    docx: {
      files: new Set(['tools/docx-diff/calls-only.ts', 'packages/docx-engine/src/index.ts']),
      // what the real runners name as strings: build outputs, the manifest, a corpus filter
      paths: new Set(['crates/', 'crates/Cargo.toml', 'crates/target/fault-probes/']),
      corpus: new Set(['docx']),
    },
    pptx: { files: new Set(['tools/pptx-diff/main.ts']), paths: new Set(), corpus: new Set() },
  },
}
const docxFaults = [
  { id: 'a', file: 'crates/docx-engine/src/save.rs' },
  { id: 'b', file: 'crates/docx-engine/src/parse.rs' },
  { id: 'c', file: 'crates/jscompat/src/regex.rs' },
]
const ids = (changed) => affectedFaults('docx', docxFaults, changed, ctx).ids

test('a change of the comparisons, their corpus or the own wasm calls runs every fault', () => {
  for (const file of [
    'tools/docx-diff/faults-b3.json',
    'packages/docx-engine/src/model.ts',
    'fixtures/any/thing.docx',
    'crates/office-wasm/src/calls/docx_save.rs',
    'crates/office-wasm/src/docx.rs',
  ])
    assert.deepEqual(ids([file]), ['a', 'b', 'c'], file)
})

test('a change of the engine itself selects its own crate faults', () => {
  assert.deepEqual(ids(['crates/docx-engine/src/other.rs']), ['a', 'b'])
  assert.deepEqual(ids(['crates/docx-engine/tests/x.rs', 'crates/jscompat/src/lib.rs']), [
    'a',
    'b',
    'c',
  ])
})

const reachedEngines = (file) =>
  Object.keys(ENGINES).filter((engine) => {
    const faults = [{ id: 'probe', file: `crates/${ENGINES[engine].crate}/src/lib.rs` }]
    return affectedFaults(engine, faults, [file], { graph, engines: ENGINES }).ids.length > 0
  })

test('shared crates reach all direct and transitive consumers, including other engines', () => {
  for (const name of ['jscompat', 'ooxml-xml', 'ooxml-pkg', 'mtx']) {
    const file = `crates/${name}/src/lib.rs`
    assert.deepEqual(reachedEngines(file), ['docx', 'pptx', 'odt'], file)
    assert.deepEqual(ids([file]), ['a', 'b', 'c'], file)
  }
  assert.deepEqual(reachedEngines('crates/omml/src/lib.rs'), ['docx', 'odt'])
  assert.deepEqual(reachedEngines('crates/saxes/src/lib.rs'), ['fileparse', 'epub'])
  assert.deepEqual(reachedEngines('crates/pptx-engine/src/scan.rs'), ['docx', 'pptx', 'odt'])
})

test('engine-specific wasm changes reach only their engine', () => {
  const pptxWasm = [{ id: 'pptx', file: 'crates/office-wasm/src/calls/pptx_parse.rs' }]
  assert.deepEqual(
    affectedFaults('pptx', pptxWasm, ['crates/office-wasm/src/epub.rs'], ctx).ids,
    [],
  )
  for (const [path, engine] of [
    ['file_parse.rs', 'fileparse'],
    ['file_parse_hwp.rs', 'fileparse'],
    ['file_parse_legacy.rs', 'fileparse'],
    ['calls/parse.rs', 'docx'],
    ['calls/parse_text.rs', 'docx'],
    ['calls/parse/drawings.rs', 'docx'],
    ['calls/save.rs', 'docx'],
    ['calls/save_parts.rs', 'docx'],
    ['calls/save/features.rs', 'docx'],
    ['calls/pptx_parse.rs', 'pptx'],
    ['calls/odt_table.rs', 'odt'],
    ['epub_pure.rs', 'epub'],
  ]) {
    const file = `crates/office-wasm/src/${path}`
    assert.deepEqual(reachedEngines(file), [engine], file)
    assert.equal(changeMode([file]), 'affected', file)
  }
})

test('the EPUB XML adapter also runs every fileparse fault through epubToText', () => {
  const file = 'crates/office-wasm/src/epub_xml.rs'
  const faults = readFaults()
  for (const engine of ['fileparse', 'epub']) {
    const { ids } = affectedFaults(engine, faults[engine], [file], { graph, engines: ENGINES })
    assert.deepEqual(
      ids,
      faults[engine].map((fault) => fault.id),
      engine,
    )
  }
})

for (const file of [
  'tools/fault-reach.mjs',
  'tools/fault-shards.mjs',
  'tools/build-rhwp-core.mjs',
  'crates/doc-converter/Cargo.toml',
  'crates/pdf-analyzer/Cargo.toml',
  'crates/pptx-engine/Cargo.toml',
  'crates/docx-engine/Cargo.toml',
  'crates/omml/Cargo.toml',
  'crates/nested/member/Cargo.toml',
]) {
  test(`a change to ${file} alone runs all faults`, () => {
    assert.equal(changeMode([file]), 'all')
    assert.deepEqual(ids([file]), ['a', 'b', 'c'])
  })
}

test('shared build inputs and unclassified wasm changes force a full PR run', () => {
  for (const file of [
    'crates/Cargo.lock',
    'crates/Cargo.toml',
    'scripts/ci/fault-plan.mjs',
    'scripts/ci/prebuilt-wasm/cargo',
    '.github/workflows/seuoffice-rust.yml',
    'crates/office-wasm/Cargo.toml',
    'crates/office-wasm/src/lib.rs',
    'crates/office-wasm/src/invoke/file_parse.rs',
    'crates/office-wasm/src/invoke/pptx.rs',
    'crates/office-wasm/src/calls/mod.rs',
    'crates/office-wasm/src/unknown.rs',
  ]) {
    assert.deepEqual(ids([file]), ['a', 'b', 'c'], file)
    assert.equal(changeMode(['crates/office-wasm/src/epub.rs', file]), 'all', file)
  }
})

test('unrelated files run no DOCX fault in a pull request', () => {
  for (const file of [
    'crates/deny.toml',
    'crates/office-wasm/src/calls/pptx_parse.rs',
    'crates/saxes/src/lib.rs',
    'apps/shell/src/main/index.ts',
    '.github/workflows/ci.yml',
    'docs/seuoffice/로드맵.md',
  ])
    assert.deepEqual(ids([file]), [], file)
})

test('a partial selection becomes the runner filter, the full one none', () => {
  const faults = { docx: { 'tools/docx-diff/faults-x.json': docxFaults }, pptx: docxFaults }
  const costs = { docx: { a: 400, b: 400, c: 400 }, pptx: {} }
  const planned = plan({
    faults,
    costs,
    selection: { docx: { 'tools/docx-diff/faults-x.json': ['a', 'b'] }, pptx: ['a', 'b', 'c'] },
  })
  const out = outputs(planned)
  assert.deepEqual(JSON.parse(out.docx_only), { 'tools/docx-diff/faults-x.json': ['a', 'b'] })
  assert.equal(JSON.parse(out.docx_matrix).include.length, 2)
  assert.equal(out.pptx_only, '')
  assert.equal(out.odt, 'false')
  assert.equal(out.odt_matrix, '{"include":[]}')
})
