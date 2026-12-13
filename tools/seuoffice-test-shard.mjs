/**
 * `node tools/seuoffice-test-shard.mjs <index> <count>`: one share of the
 * root `test` script's workspaces, run one after another like `npm test`.
 * CI runs every share on its own runner at the same time (the `test` job's
 * matrix in .github/workflows/ci.yml), so the suite ends when the slowest
 * share does instead of after the sum of all of them.
 *
 *   node tools/seuoffice-test-shard.mjs --plan <count>   print the shares
 *
 * With --prebuilt the CI sidecar is already on disk. Split the three
 * longest Vitest suites, and keep the native sheets suite whole.
 * Every part of the root test script lands in exactly one share.
 */
import { spawnSync } from 'node:child_process'
import { accessSync, constants, readFileSync } from 'node:fs'

/**
 * Approximate workspace test seconds from CI runs 49090730754 and 49101186850.
 * The split balances on these. A workspace not listed counts as
 * DEFAULT_SECONDS. Stale numbers only unbalance the shares, they never drop a
 * workspace.
 */
const SECONDS = {
  '@seuoffice/docs': 400,
  '@seuoffice/sheets': 440,
  '@seuoffice/cli': 210,
  '@seuoffice/slides': 380,
  '@seuoffice/markdown': 117,
  '@seuoffice/shell': 90,
  '@seuoffice/pdf': 110,
  '@seuoffice/hwp': 120,
  '@seuoffice/docx-engine': 75,
  '@seuoffice/mindmap': 33,
  '@seuoffice/pptx-engine': 32,
  '@seuoffice/html': 30,
  '@seuoffice/html2docx': 26,
  '@seuoffice/ui': 22,
}
const DEFAULT_SECONDS = 10

/** What the first share's runner does besides tests: lint and typecheck (ci.yml) */
const FIRST_SHARE_HEAD_START = 380

/** The workspaces the root `test` script runs, in its order */
function testWorkspaces() {
  const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'))
  const names = [...String(pkg.scripts?.test ?? '').matchAll(/npm run test -w (\S+)/g)].map(
    (match) => match[1],
  )
  if (names.length === 0)
    throw new Error('no "npm run test -w <workspace>" in the root test script')
  return names
}

function testJobs(prebuilt) {
  return testWorkspaces().flatMap((name) => {
    const seconds = SECONDS[name] ?? DEFAULT_SECONDS
    if (!prebuilt || !['@seuoffice/docs', '@seuoffice/slides', '@seuoffice/sheets'].includes(name))
      return [{ name, script: 'test', seconds }]
    if (name === '@seuoffice/slides') {
      // File sharding keeps all collaboration seeds on one runner (504s
      // in run 49104481372). The complement also runs every unseeded test.
      const oddSeed = String.raw`\(seed \d*[13579]\)`
      return [oddSeed, String.raw`^(?![\s\S]*${oddSeed})`].map((pattern) => ({
        name,
        script: 'test',
        pattern,
        seconds: 320,
      }))
    }
    const sheets = name === '@seuoffice/sheets'
    const jobs = ['1/2', '2/2'].map((shard) => ({
      name,
      script: sheets ? 'test:app' : 'test',
      seconds: seconds / 2,
      shard,
    }))
    if (sheets) jobs.push({ name, script: 'native:test', seconds: 60 })
    return jobs
  })
}

function label({ name, script, shard, pattern }) {
  return [name, script, shard, pattern].filter(Boolean).join(' ')
}

/** Longest first, each into the lightest share so far; keep the root script's order. */
function split(jobs, count) {
  const loads = Array.from({ length: count }, (_, i) => (i === 0 ? FIRST_SHARE_HEAD_START : 0))
  const shareOf = new Map()
  for (const job of [...jobs].sort((a, b) => b.seconds - a.seconds)) {
    const lightest = loads.indexOf(Math.min(...loads))
    shareOf.set(job, lightest)
    loads[lightest] += job.seconds
  }
  const shares = Array.from({ length: count }, (_, i) =>
    jobs.filter((job) => shareOf.get(job) === i),
  )
  const assigned = shares.flat()
  if (assigned.length !== jobs.length || new Set(assigned.map(label)).size !== jobs.length)
    throw new Error('the shares do not cover every test job exactly once')
  return { shares, loads }
}

function positiveInt(text, what) {
  const value = Number.parseInt(text ?? '', 10)
  if (!Number.isInteger(value) || value < 1) throw new Error(`${what} must be a positive integer`)
  return value
}

const [first, second, mode] = process.argv.slice(2)
const prebuilt = mode === '--prebuilt'
const planOnly = first === '--plan'
const count = positiveInt(second, 'the share count')
const { shares, loads } = split(testJobs(prebuilt), count)

if (planOnly) {
  shares.forEach((share, i) =>
    console.log(`${i + 1}/${count} ~${loads[i]}s  ${share.map(label).join(', ')}`),
  )
} else {
  const index = positiveInt(first, 'the share index')
  if (index > count) throw new Error(`share ${index} of ${count} does not exist`)
  const share = shares[index - 1]
  if (prebuilt)
    accessSync('apps/sheets/native/xlsx-engine/target/release/xlsx-sidecar', constants.X_OK)
  console.log(`share ${index}/${count}: ${share.length} jobs\n  ${share.map(label).join('\n  ')}`)
  for (const { name, script, shard, pattern } of share) {
    const args = ['run', script, '-w', name]
    if (shard) args.push('--', `--shard=${shard}`)
    if (pattern) args.push('--', `--testNamePattern=${pattern}`)
    const run = spawnSync('npm', args, {
      stdio: 'inherit',
      shell: process.platform === 'win32',
    })
    if (run.status !== 0) {
      console.error(`${name} failed`)
      process.exit(run.status ?? 1)
    }
  }
}
