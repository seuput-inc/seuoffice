/**
 * Plans the fault jobs of `seuoffice rust`: which faults run, and over how
 * many runners, so that each runner holds a few minutes of faults.
 *
 *   node scripts/ci/fault-plan.mjs [--base <ref>] [--github-output] [--target <seconds>]
 *
 * The mode is tools/fault-reach.mjs's (`faultMode`, from the same environment:
 * GITHUB_EVENT_NAME, GITHUB_REF, ALL_FAULTS, DOCX_FAULTS, ODT_FAULTS):
 *
 *   all       every fault of every engine: a main push, the nightly run, an
 *             untargeted manual main run, `full` or `all_faults`, or changes
 *             to shared build inputs or unclassified office-wasm files
 *   affected  a pull request or a branch run. Run every fault of an engine
 *             if its comparisons, runner, catalogs, corpus, office-wasm calls
 *             or a direct or transitive dependency changed. Otherwise select
 *             faults by the crate containing the mutated file.
 *
 * DOCX_FAULTS (a catalog) and ODT_FAULTS (ids) still pick their faults alone,
 * as before.
 *
 * Shards: an engine's faults over ceil(seconds / target) runners, at most its
 * cap and its fault count; the seconds are the engine's fault-costs.json (a
 * fault it does not know counts as the median, as in tools/fault-shards.mjs).
 * Every fault runner packs its share by those same seconds, so the matrix
 * here names only the count.
 *
 * With --github-output it writes, per engine, `<engine>_matrix` (a matrix
 * object `{"include": [...]}`; empty `include` when nothing runs),
 * `<engine>_only` (the selected ids for the runner's filter, empty when all of
 * them run; for DOCX an object of catalog to names) and `<engine>=true|false`,
 * plus `docx_files` as tools/fault-reach.mjs wrote it, and a table to the
 * step summary.
 */
import { execFileSync } from 'node:child_process'
import { appendFileSync, existsSync, readFileSync, readdirSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import vm from 'node:vm'
import { readCosts } from '../../tools/fault-shards.mjs'
import {
  ENGINES,
  crateGraph,
  docxFaultFiles,
  faultMode,
  gatePathReach,
  gatePrograms,
} from '../../tools/fault-reach.mjs'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..')

/** Runners an engine may take at once, whatever its seconds. */
export const CAPS = { docx: 24, pptx: 48, odt: 26, fileparse: 46, epub: 20 }
/** Seconds of faults a runner is given; setup and baselines come on top. */
export const TARGET_SECONDS = 360

/**
 * The `[id, function, file, ...]` table of a fault runner that keeps its
 * faults in its own source (tools/pptx-diff/faults.mjs, tools/odt-diff/faults.mjs),
 * read without running the runner: the table is literals and `leaf + '...'`.
 */
export function inlineFaults(source) {
  const leaf = /^const leaf = '([^']+)'$/m.exec(source)?.[1]
  const start = source.indexOf('\nconst faults = [\n')
  const end = source.indexOf('\n]\n', start)
  if (leaf === undefined || start < 0 || end < 0) throw new Error('no fault table found')
  const table = vm.runInNewContext(source.slice(start + '\nconst faults = '.length, end + 2), {
    leaf,
  })
  // the table is of the sandbox's realm; the answer is of this one
  return Array.from(table, (entry) => {
    const [id, , file] = entry
    if (typeof id !== 'string' || typeof file !== 'string')
      throw new Error(`a fault entry without an id and a file: ${JSON.stringify(entry)}`)
    return { id, file }
  })
}

/** Every engine's faults as `{id, file}`; DOCX's by catalog. */
export function readFaults(at = root) {
  const read = (path) => readFileSync(resolve(at, path), 'utf8')
  const catalogs = readdirSync(resolve(at, 'tools/docx-diff'))
    .filter((name) => /^faults-[^/]+\.json$/.test(name))
    .sort()
    .map((name) => `tools/docx-diff/${name}`)
  return {
    docx: Object.fromEntries(
      catalogs.map((catalog) => [
        catalog,
        JSON.parse(read(catalog)).faults.map(({ name, file }) => ({ id: name, file })),
      ]),
    ),
    pptx: inlineFaults(read('tools/pptx-diff/faults.mjs')),
    odt: inlineFaults(read('tools/odt-diff/faults.mjs')),
    fileparse: JSON.parse(read('tools/fileparse-diff/faults.json')).map(({ id, file }) => ({
      id,
      file,
    })),
    epub: JSON.parse(read('tools/epub-diff/faults.json')).map(({ id, file }) => ({ id, file })),
  }
}

export const COST_FILES = {
  docx: 'tools/docx-diff/fault-costs.json',
  pptx: 'tools/pptx-diff/fault-costs.json',
  odt: 'tools/odt-diff/fault-costs.json',
  fileparse: 'tools/fileparse-diff/fault-costs.json',
  epub: 'tools/epub-diff/fault-costs.json',
}

/** Seconds of each id by the cost file; an unknown fault counts as the median known one. */
export function secondsOf(ids, costs) {
  const known = ids
    .map((id) => costs[id])
    .filter((s) => typeof s === 'number')
    .sort((a, b) => a - b)
  const fallback = known.length > 0 ? known[Math.floor(known.length / 2)] : 60
  return ids.map((id) => (typeof costs[id] === 'number' ? costs[id] : fallback))
}

/** How many runners `seconds` of faults take: at least one, at most `cap` and one per fault. */
export function shardCount(seconds, { target = TARGET_SECONDS, cap }) {
  if (seconds.length === 0) return 0
  const total = seconds.reduce((sum, s) => sum + s, 0)
  return Math.max(1, Math.min(cap, seconds.length, Math.ceil(total / target)))
}

// Shared inputs and unknown wasm files require every engine. Known wasm files list their callers.
function sharedOrWasmScope(file) {
  if (
    // Cargo unifies features of shared dependencies across workspace members.
    /^crates\/(.+\/)?Cargo\.toml$/.test(file) ||
    file === 'crates/Cargo.lock' ||
    /^tools\/fault-[^/]*\.mjs$/.test(file) ||
    file === 'tools/build-rhwp-core.mjs' ||
    file.startsWith('scripts/ci/') ||
    file === '.github/workflows/seuoffice-rust.yml'
  )
    return 'all'
  if (!file.startsWith('crates/office-wasm/')) return undefined

  const path = file.slice('crates/office-wasm/'.length)
  // Both epub.rs and file_parse.rs dispatch epubToText to epub_xml::run_named.
  if (path === 'src/epub_xml.rs') return ['epub', 'fileparse']
  if (/^src\/calls\/(?:parse|save)(?:[_/][a-z0-9_]+)?\.rs$/.test(path)) return ['docx']
  const match =
    /^src\/(?:calls\/)?(docx|pptx|odt|file_parse|fileparse|epub)(?:_[a-z0-9_]+)?\.rs$/.exec(path)
  if (!match) return 'all'
  return [match[1] === 'file_parse' ? 'fileparse' : match[1]]
}

export function changeMode(changed) {
  return changed.some((file) => sharedOrWasmScope(file) === 'all') ? 'all' : 'affected'
}

/**
 * The faults of one engine a pull request can move (the `affected` rule of
 * the header). `ctx` is tools/fault-reach.mjs's: engines, graph, programs.
 * Answers `{ ids, why }`: the selected ids in the order given, and for each
 * reason the changed files that gave it.
 */
export function affectedFaults(engine, faults, changed, ctx) {
  const crateDirs = [...ctx.graph.dirs].sort(([, a], [, b]) => b.length - a.length)
  const ownerCrate = (file) => crateDirs.find(([, dir]) => file.startsWith(`${dir}/`))?.[0]
  const engineCrate = ctx.engines[engine].crate
  const dependencies = ctx.graph.closure(engineCrate)
  const why = { gate: [], wasm: [], dependency: [], crate: [] }
  const crates = new Set()
  for (const file of changed) {
    const scope = sharedOrWasmScope(file)
    if (scope === 'all') why.gate.push(file)
    else if (scope) {
      if (scope.includes(engine)) why.wasm.push(file)
    } else if (!file.startsWith('crates/')) {
      // Gate programs name crates/ as an output path, not a source dependency.
      if (gatePathReach(file, ctx).includes(engine)) why.gate.push(file)
    } else {
      const crate = ownerCrate(file)
      if (crate === undefined) continue
      if (crate !== engineCrate && dependencies.has(crate)) why.dependency.push(file)
      else {
        crates.add(crate)
        why.crate.push(file)
      }
    }
  }
  if (why.gate.length || why.wasm.length || why.dependency.length)
    return { ids: faults.map((f) => f.id), why }
  const ids = faults.filter((f) => crates.has(ownerCrate(f.file))).map((f) => f.id)
  return { ids, why: ids.length > 0 ? why : { gate: [], wasm: [], dependency: [], crate: [] } }
}

/**
 * The plan: per engine the selected ids (`null` for all), the shard count and
 * the estimated seconds. `selection` maps an engine (and for DOCX a catalog)
 * to its selected ids, or to `null` for every fault, or leaves it out when
 * none runs.
 */
export function plan({ faults, costs, selection, target = TARGET_SECONDS }) {
  const result = {}
  const shardsOf = (engine, all, chosen) => {
    const ids = chosen ?? all.map((f) => f.id)
    const seconds = secondsOf(ids, costs[engine])
    return {
      only: chosen === null || ids.length === all.length ? null : ids,
      selected: ids.length,
      total: all.length,
      seconds: seconds.reduce((sum, s) => sum + s, 0),
      count: shardCount(seconds, { target, cap: CAPS[engine] }),
    }
  }
  for (const engine of ['pptx', 'odt', 'fileparse', 'epub']) {
    if (!(engine in selection)) continue
    const entry = shardsOf(engine, faults[engine], selection[engine])
    if (entry.count > 0) result[engine] = entry
  }
  if (selection.docx) {
    const catalogs = {}
    for (const [catalog, chosen] of Object.entries(selection.docx)) {
      const entry = shardsOf('docx', faults.docx[catalog] ?? [], chosen)
      if (entry.count > 0) catalogs[catalog] = entry
    }
    if (Object.keys(catalogs).length > 0) result.docx = catalogs
  }
  return result
}

/** The matrix object and the runner filter of each engine, as the workflow reads them. */
export function outputs(planned) {
  const out = {}
  for (const engine of ['pptx', 'odt', 'fileparse', 'epub']) {
    const entry = planned[engine]
    const include = entry
      ? Array.from({ length: entry.count }, (_, shard) => ({ shard, count: entry.count }))
      : []
    out[`${engine}_matrix`] = JSON.stringify({ include })
    out[`${engine}_only`] = entry?.only ? entry.only.join(',') : ''
    out[engine] = String(include.length > 0)
  }
  const catalogs = planned.docx ?? {}
  const include = Object.entries(catalogs).flatMap(([catalog, entry]) =>
    Array.from({ length: entry.count }, (_, shard) => ({ catalog, shard, count: entry.count })),
  )
  out.docx_matrix = JSON.stringify({ include })
  out.docx_only = JSON.stringify(
    Object.fromEntries(
      Object.entries(catalogs)
        .filter(([, entry]) => entry.only)
        .map(([catalog, entry]) => [catalog, entry.only]),
    ),
  )
  out.docx = String(include.length > 0)
  out.docx_files = JSON.stringify(Object.keys(catalogs))
  return out
}

/** A Markdown table of the plan for the step summary. */
export function summary(mode, planned, reasons = {}) {
  const rows = []
  const row = (name, entry, why) =>
    rows.push(
      `| ${name} | ${entry.selected}/${entry.total} | ${Math.round(entry.seconds / 60)} | ` +
        `${entry.count} | ${why ?? ''} |`,
    )
  for (const [catalog, entry] of Object.entries(planned.docx ?? {}))
    row(`docx ${catalog.replace('tools/docx-diff/', '')}`, entry, reasons.docx)
  for (const engine of ['pptx', 'odt', 'fileparse', 'epub'])
    if (planned[engine]) row(engine, planned[engine], reasons[engine])
  return [
    `### Fault probes (${mode})`,
    '',
    '| engine | faults | fault minutes | runners | why |',
    '| --- | --- | --- | --- | --- |',
    ...(rows.length > 0 ? rows : ['| none | 0 | 0 | 0 | no changed file reaches a fault |']),
    '',
  ].join('\n')
}

const reasonText = (why) =>
  Object.entries(why)
    .filter(([, files]) => files.length > 0)
    .map(
      ([kind, files]) =>
        `${kind}: ${files.slice(0, 3).join(', ')}${files.length > 3 ? ` +${files.length - 3}` : ''}`,
    )
    .join('; ')

function main(args) {
  const option = (name) => {
    const at = args.indexOf(name)
    return at >= 0 ? args[at + 1] : undefined
  }
  const env = process.env
  let mode = faultMode({
    eventName: env.GITHUB_EVENT_NAME,
    ref: env.GITHUB_REF,
    allFaults: env.ALL_FAULTS === 'true',
    docxFaults: env.DOCX_FAULTS,
    odtFaults: env.ODT_FAULTS,
  })
  const target = Number(option('--target') ?? TARGET_SECONDS)
  const faults = readFaults()
  const costs = Object.fromEntries(
    Object.entries(COST_FILES).map(([engine, path]) => [engine, readCosts(resolve(root, path))]),
  )
  const selection = {}
  const reasons = {}
  const run = (program, list) =>
    execFileSync(program, list, { cwd: root, encoding: 'utf8', maxBuffer: 256 << 20 })
  let changed = []
  if (mode === 'affected' && !env.DOCX_FAULTS && !env.ODT_FAULTS) {
    const base = option('--base')
    if (!base) throw new Error('affected mode needs --base <ref>')
    changed = run('git', ['diff', '--name-only', '-z', '--no-renames', base, 'HEAD'])
      .split('\0')
      .filter(Boolean)
    mode = changeMode(changed)
    console.log(`${changed.length} changed files since ${base}`)
  }
  if (env.DOCX_FAULTS || env.ODT_FAULTS) {
    // a targeted run: the named catalog or ids, every fault of them
    if (env.DOCX_FAULTS) {
      const catalog = env.DOCX_FAULTS
      if (!existsSync(resolve(root, catalog))) throw new Error(`no catalog ${catalog}`)
      faults.docx[catalog] ??= JSON.parse(readFileSync(resolve(root, catalog), 'utf8')).faults.map(
        ({ name, file }) => ({ id: name, file }),
      )
      selection.docx = { [catalog]: null }
    }
    if (env.ODT_FAULTS) selection.odt = env.ODT_FAULTS.split(',').map((id) => id.trim())
  } else if (mode === 'all') {
    for (const engine of ['pptx', 'odt', 'fileparse', 'epub']) selection[engine] = null
    selection.docx = Object.fromEntries(
      docxFaultFiles({ reached: true, files: Object.keys(faults.docx) }).map((c) => [c, null]),
    )
    for (const engine of Object.keys(ENGINES)) reasons[engine] = 'all faults'
  } else {
    const metadata = JSON.parse(
      run('cargo', [
        'metadata',
        '--format-version',
        '1',
        '--locked',
        '--manifest-path',
        'crates/Cargo.toml',
      ]),
    )
    const ctx = { engines: ENGINES, graph: crateGraph(metadata), programs: gatePrograms(ENGINES) }
    for (const engine of ['pptx', 'odt', 'fileparse', 'epub']) {
      const { ids, why } = affectedFaults(engine, faults[engine], changed, ctx)
      if (ids.length > 0) {
        selection[engine] = ids
        reasons[engine] = reasonText(why)
      }
    }
    const catalogs = {}
    for (const [catalog, list] of Object.entries(faults.docx)) {
      const { ids, why } = affectedFaults('docx', list, changed, ctx)
      if (ids.length > 0) {
        catalogs[catalog] = ids
        reasons.docx = reasonText(why)
      }
    }
    if (Object.keys(catalogs).length > 0) selection.docx = catalogs
  }
  const planned = plan({ faults, costs, selection, target })
  const table = summary(mode, planned, reasons)
  console.log(table)
  if (args.includes('--github-output')) {
    for (const [key, value] of Object.entries(outputs(planned)))
      appendFileSync(env.GITHUB_OUTPUT, `${key}=${value}\n`)
    if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, `${table}\n`)
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) main(process.argv.slice(2))
