/**
 * The native-host IPC evidence over several runners (.github/workflows/seuoffice-native-host.yml).
 *
 * The real-app specs of crates/shell/e2e/native-host run one after another, each on its own
 * throwaway profile and its own folders, so a share of them runs anywhere the app does. The app
 * is built once per OS; the renderer bundles once, on Linux; each share stages them, runs its
 * specs and checks them on its own runner (crates/shell/ci/native-host-check.mjs, the same paths
 * as a single job), and the receipts of the shares are put back together per OS.
 *
 *   node scripts/ci/native-host.mjs shard <index>/<count>
 *       prints the comma list of specs of that share (each spec in exactly one share)
 *   node scripts/ci/native-host.mjs stage-mac <SeuOffice.app>
 *       copies every resource of crates/shell/bundle/macos.conf.json that is built here and is
 *       not in the bundle yet into its Contents/Resources (the bundle was made before the
 *       renderer bundles came); the caller signs the bundle again
 *   node scripts/ci/native-host.mjs merge [--expect <a,b,...>] <out> <share> ...
 *       the records of every share below <out> and one receipts.json of them all, as
 *       native-host-check.mjs writes it for one job: same OS and commit, receipts and results
 *       of every share in share order. With --expect, a spec of the list that left no records
 *       (its share did not run) fails the merge after the rest is written.
 */
import {
  cpSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { parseShard, planShards } from '../../tools/fault-shards.mjs'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
const shell = resolve(root, 'crates/shell')

/**
 * What a spec costs, in seconds of a runner: every run starts the app and waits for its steps;
 * a run that is killed waits for the recovery copy first (measured on the hosted runners, 15 s to
 * 90 s a spec).
 */
export function specSeconds(spec) {
  return spec.runs.reduce((sum, run) => sum + (run.end === 'kill' ? 45 : 30), 0)
}

/**
 * The specs that must run on one runner: a spec whose expectation is controlled by another
 * spec's (`rule.control.spec`, a damaged copy beside its undamaged run) is checked against that
 * spec's records, so the two stay together. Answers groups of spec names, in spec order.
 */
export function specGroups(specs) {
  const names = Object.keys(specs)
  const groupOf = new Map(names.map((name) => [name, name]))
  const find = (name) => (groupOf.get(name) === name ? name : find(groupOf.get(name)))
  for (const name of names)
    for (const expectation of specs[name].expect ?? []) {
      const control = expectation.rule?.control?.spec
      if (control === undefined) continue
      if (!groupOf.has(control)) throw new Error(`${name} is controlled by an unknown ${control}`)
      groupOf.set(find(name), find(control))
    }
  const groups = new Map()
  for (const name of names) groups.set(find(name), [...(groups.get(find(name)) ?? []), name])
  return [...groups.values()]
}

/** The specs of one share: the longest group first into the lightest share, by `specSeconds`. */
export function shareOf(specs, index, count) {
  const groups = specGroups(specs)
  const keys = groups.map((group) => group.join('+'))
  const costs = Object.fromEntries(
    groups.map((group, i) => [keys[i], group.reduce((sum, n) => sum + specSeconds(specs[n]), 0)]),
  )
  const mine = new Set(planShards(keys, costs, count).shards[index])
  return groups.filter((_, i) => mine.has(keys[i])).flat()
}

/**
 * `[source, destination]` of each resource of the config that is built here and missing from
 * the bundle's Resources folder.
 */
export function missingResources(resources, resourcesDir, builtSource) {
  const missing = []
  for (const [source, destination] of Object.entries(resources)) {
    const found = builtSource(source)
    if (found && !existsSync(join(resourcesDir, destination))) missing.push([found, destination])
  }
  return missing
}

/** One report of the shares' reports: they must agree on the OS and the commit. */
export function mergeReports(reports) {
  if (reports.length === 0) throw new Error('no share left a receipts.json')
  const [{ os, head_sha }] = reports
  for (const report of reports) {
    if (report.os !== os || report.head_sha !== head_sha)
      throw new Error(
        `the shares disagree: ${report.os} ${report.head_sha} beside ${os} ${head_sha}`,
      )
  }
  return {
    os,
    head_sha,
    receipts: reports.flatMap((report) => report.receipts ?? []),
    results: reports.flatMap((report) => report.results ?? []),
  }
}

/** The folder below `dir` that holds receipts.json, wherever the artifact put its root. */
function reportFolder(dir, depth = 4) {
  if (existsSync(join(dir, 'receipts.json'))) return dir
  if (depth === 0 || !existsSync(dir)) return undefined
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue
    const found = reportFolder(join(dir, entry.name), depth - 1)
    if (found) return found
  }
  return undefined
}

async function main([command, ...args]) {
  if (command === 'shard') {
    const { SPECS } = await import(pathToFileURL(join(shell, 'e2e/native-host/specs.mjs')).href)
    const { index, count } = parseShard(args[0])
    console.log(shareOf(SPECS, index, count).join(','))
  } else if (command === 'stage-mac') {
    const app = resolve(args[0])
    const { builtSource } = await import(pathToFileURL(join(shell, 'e2e/stage-resources.mjs')).href)
    const config = JSON.parse(readFileSync(join(shell, 'bundle/macos.conf.json'), 'utf8'))
    const resourcesDir = join(app, 'Contents/Resources')
    for (const [found, destination] of missingResources(
      config.bundle.resources,
      resourcesDir,
      builtSource,
    )) {
      const target = join(resourcesDir, destination)
      mkdirSync(dirname(target), { recursive: true })
      cpSync(found, target, { recursive: statSync(found).isDirectory() })
      console.error(`staged ${destination}`)
    }
  } else if (command === 'merge') {
    // --expect a,b: the specs every share together ran; one without records fails the merge
    const expect = args[0] === '--expect' ? args[1].split(',').filter(Boolean) : null
    const [out, ...shares] = expect ? args.slice(2) : args
    const reports = []
    const seen = new Set()
    for (const share of shares) {
      const folder = reportFolder(share)
      if (!folder) {
        console.error(`::warning::${share} has no receipts.json`)
        continue
      }
      for (const entry of readdirSync(folder, { withFileTypes: true })) {
        if (!entry.isDirectory()) continue
        if (seen.has(entry.name)) throw new Error(`the spec ${entry.name} ran in two shares`)
        seen.add(entry.name)
        cpSync(join(folder, entry.name), join(out, entry.name), { recursive: true })
      }
      reports.push(JSON.parse(readFileSync(join(folder, 'receipts.json'), 'utf8')))
    }
    mkdirSync(out, { recursive: true })
    const report = mergeReports(reports)
    writeFileSync(join(out, 'receipts.json'), `${JSON.stringify(report, null, 2)}\n`)
    console.log(
      `${report.os} ${report.head_sha}: ${seen.size} specs, ${report.receipts.length} receipts`,
    )
    const missing = (expect ?? []).filter((name) => !seen.has(name))
    if (missing.length > 0) {
      console.error(`::error::no records of ${missing.length} specs: ${missing.join(', ')}`)
      process.exitCode = 1
    }
  } else {
    console.error(
      'usage: native-host.mjs shard <i>/<n> | stage-mac <app> | merge [--expect a,b] <out> <share> ...',
    )
    process.exitCode = 64
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) await main(process.argv.slice(2))
