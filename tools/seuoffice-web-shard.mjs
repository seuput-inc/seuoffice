/**
 * `node tools/seuoffice-web-shard.mjs <index> <count> [<grep-invert>]`: one share of the web
 * Playwright suite (apps/web/tests) as a `playwright test --test-list` file, on stdout. Each
 * `web (n)` runner of .github/workflows/seuoffice.yml runs one share.
 *
 *   node tools/seuoffice-web-shard.mjs --plan <count> [<grep-invert>]   print the shares
 *
 * Playwright's own --shard cuts the alphabetical list of tests into equal counts, so the slow
 * co-editing and view-mode specs, which sit next to each other, filled one runner for five
 * minutes while others idled for half of one. Here the shares balance on measured seconds. A spec
 * file stays whole in one share unless it alone outweighs a share; then it splits by browser
 * project and, still too heavy, by its top-level describe or test.
 *
 * The tests come from `playwright test --list` with the same grep-invert the run uses, and the
 * share is checked against them the way Playwright reads a test list: every listed test must be
 * selected by exactly its own share, so a spec added, renamed or defined in a helper file is never
 * skipped or run twice.
 */
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

/**
 * Seconds per browser project and spec file, from CI run 49152145584 (the json reporter). The
 * split balances on these. A spec not listed counts DEFAULT_SECONDS_PER_TEST for each test.
 * Stale numbers only unbalance the shares, they never drop a test.
 */
const SECONDS = {
  'chromium ai-relay.spec.ts': 15,
  'chromium collab-docs-presence.spec.ts': 3,
  'chromium collab-docs-quiet.spec.ts': 103,
  'chromium collab-docs-tracking.spec.ts': 6,
  'chromium collab-docs.spec.ts': 15,
  'chromium collab-history-formats.spec.ts': 7,
  'chromium collab-hwp.spec.ts': 31,
  'chromium collab-pdf-presence.spec.ts': 3,
  'chromium collab-pdf.spec.ts': 82,
  'chromium collab-recovery-docx.spec.ts': 31,
  'chromium collab-recovery-pdf.spec.ts': 31,
  'chromium collab-recovery-pptx.spec.ts': 41,
  'chromium collab-recovery-unavailable.spec.ts': 8,
  'chromium collab-recovery-xlsx.spec.ts': 40,
  'chromium collab-sheets-presence.spec.ts': 4,
  'chromium collab-sheets.spec.ts': 197,
  'chromium collab-slides-presence.spec.ts': 3,
  'chromium collab-slides.spec.ts': 80,
  'chromium docs-narrow-layout.spec.ts': 4,
  'webkit docs-narrow-layout.spec.ts': 8,
  'chromium edit-slides.spec.ts': 12,
  'chromium embed-dialogs.spec.ts': 7,
  'webkit embed-dialogs.spec.ts': 16,
  'chromium embed-dirty.spec.ts': 3,
  'chromium embed-narrow-ribbon.spec.ts': 15,
  'webkit embed-narrow-ribbon.spec.ts': 20,
  'chromium embed-origins.spec.ts': 27,
  'chromium embed-pdf-narrow.spec.ts': 3,
  'webkit embed-pdf-narrow.spec.ts': 5,
  'chromium embed-storage.spec.ts': 252,
  'chromium embed-text-size.spec.ts': 8,
  'chromium embed-thumbnail.spec.ts': 20,
  'webkit embed-thumbnail.spec.ts': 40,
  'chromium embed-zotero.spec.ts': 4,
  'webkit embed-zotero.spec.ts': 9,
  'chromium encrypted.spec.ts': 30,
  'chromium fonts.spec.ts': 9,
  'chromium open.spec.ts': 7,
  'chromium save-docs.spec.ts': 9,
  'chromium save-hwp.spec.ts': 16,
  'chromium save-pdf.spec.ts': 4,
  'chromium save-slides.spec.ts': 8,
  'chromium save-xlsx.spec.ts': 37,
  'chromium sheet-error-notice.spec.ts': 18,
  'chromium view-mode-focus.spec.ts': 130,
  'webkit view-mode-focus.spec.ts': 138,
  'chromium view-mode-ui.spec.ts': 116,
  'webkit view-mode-ui.spec.ts': 135,
  'chromium xlsx-floating-picture.spec.ts': 12,
  'webkit xlsx-floating-picture.spec.ts': 20,
  'chromium xlsx-open-ready.spec.ts': 35,
}
const DEFAULT_SECONDS_PER_TEST = 5

const WEB = fileURLToPath(new URL('../apps/web/', import.meta.url))
const SEP = ' › '

/**
 * Every test the run would see: its project, the spec file that defines it (the one Playwright
 * loads), the file its `test()` call sits in (a helper such as collab.ts for shared suites) and
 * its describe and test titles.
 */
function listTests(grepInvert) {
  const args = ['playwright', 'test', '--list', '--reporter=json']
  if (grepInvert) args.push('--grep-invert', grepInvert)
  const report = JSON.parse(
    execFileSync('npx', args, {
      cwd: WEB,
      encoding: 'utf8',
      maxBuffer: 64 << 20,
      stdio: ['ignore', 'pipe', 'inherit'],
      shell: process.platform === 'win32',
    }),
  )
  const tests = []
  const walk = (suite, spec, titles) => {
    for (const entry of suite.specs ?? [])
      for (const test of entry.tests)
        tests.push({
          project: test.projectName,
          spec,
          file: entry.file,
          titles: [...titles, entry.title],
        })
    for (const child of suite.suites ?? []) walk(child, spec, [...titles, child.title])
  }
  for (const suite of report.suites ?? []) walk(suite, suite.file, [])
  if (tests.length === 0) throw new Error('playwright listed no web tests')
  for (const test of tests)
    for (const title of test.titles)
      if (title.includes('›') || title.includes('>') || title !== title.trim())
        throw new Error(`a test list cannot name "${title}" (${test.spec})`)
  return tests
}

const groupBy = (items, key) => {
  const groups = new Map()
  for (const item of items) groups.set(key(item), [...(groups.get(key(item)) ?? []), item])
  return [...groups.values()]
}

/** The units the shares take whole: a spec file, or its pieces when it alone outweighs a share. */
function units(tests, count) {
  const weightOf = (group) => {
    const known = SECONDS[`${group[0].project} ${group[0].spec}`]
    return known === undefined ? group.length * DEFAULT_SECONDS_PER_TEST : known
  }
  // seconds per test of each project's run of a spec
  const perTest = new Map()
  for (const group of groupBy(tests, (t) => `${t.project} ${t.spec}`))
    for (const test of group) perTest.set(test, weightOf(group) / group.length)
  const seconds = (group) => group.reduce((sum, test) => sum + perTest.get(test), 0)
  const target = seconds(tests) / count
  const out = []
  for (const spec of groupBy(tests, (t) => t.spec)) {
    if (seconds(spec) <= target) out.push(spec)
    else
      for (const project of groupBy(spec, (t) => t.project)) {
        if (seconds(project) <= target) out.push(project)
        else out.push(...groupBy(project, (t) => t.titles[0]))
      }
  }
  return out.map((tests) => ({ tests, seconds: seconds(tests) }))
}

/** Longest first, each into the lightest share so far. */
function split(tests, count) {
  const loads = new Array(count).fill(0)
  const shares = Array.from({ length: count }, () => [])
  const ordered = units(tests, count).sort(
    (a, b) => b.seconds - a.seconds || key(a.tests[0]).localeCompare(key(b.tests[0])),
  )
  for (const unit of ordered) {
    const lightest = loads.indexOf(Math.min(...loads))
    shares[lightest].push(...unit.tests)
    loads[lightest] += unit.seconds
  }
  // an empty test list would run nothing and pass
  if (shares.some((share) => share.length === 0))
    throw new Error(`${tests.length} tests cannot fill ${count} shares`)
  return { shares, loads }
}

const key = (test) => [test.project, test.spec, ...test.titles].join(SEP)

/**
 * A share's test list: each test by its full title path. A test defined in a helper file is
 * named under that file, and its spec gets a line of its own so that Playwright loads it.
 */
function lines(share) {
  const out = new Set()
  for (const test of share) {
    out.add(`[${test.project}]${SEP}${[test.spec, ...test.titles].join(SEP)}`)
    if (test.file !== test.spec)
      out.add(`[${test.project}]${SEP}${[test.file, ...test.titles].join(SEP)}`)
  }
  return [...out]
}

/** What Playwright runs for a test list (loadTestList of its runner): the spec loads, the test matches. */
function selects(list, test) {
  const parsed = list.map((line) => {
    const [project, file, ...titles] = line.split(SEP)
    return { project: project.slice(1, -1), file, titles }
  })
  const loads = parsed.some((d) => d.file === test.spec)
  const matches = parsed.some(
    (d) =>
      d.project === test.project &&
      d.file === test.file &&
      d.titles.length <= test.titles.length &&
      d.titles.every((title, i) => title === test.titles[i]),
  )
  return loads && matches
}

function positiveInt(text, what) {
  const value = Number.parseInt(text ?? '', 10)
  if (!Number.isInteger(value) || value < 1) throw new Error(`${what} must be a positive integer`)
  return value
}

const [first, second, grepInvert] = process.argv.slice(2)
const count = positiveInt(second, 'the share count')
const tests = listTests(grepInvert)
const { shares, loads } = split(tests, count)
const lists = shares.map(lines)
for (const test of tests) {
  const owners = lists.flatMap((list, i) => (selects(list, test) ? [i] : []))
  if (owners.length !== 1 || !shares[owners[0]].includes(test))
    throw new Error(`${key(test)} is selected by shares [${owners.map((i) => i + 1)}]`)
}

if (first === '--plan') {
  shares.forEach((share, i) => {
    const specs = groupBy(share, (t) => `${t.project} ${t.spec}`).map(
      (group) => `${group[0].project} ${group[0].spec} (${group.length})`,
    )
    console.log(`${i + 1}/${count} ~${Math.round(loads[i])}s  ${specs.join(', ')}`)
  })
} else {
  const index = positiveInt(first, 'the share index')
  if (index > count) throw new Error(`share ${index} of ${count} does not exist`)
  console.log(lists[index - 1].join('\n'))
}
