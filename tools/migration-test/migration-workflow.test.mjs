import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'

const workflowPath = join(import.meta.dirname, '../../.github/workflows/seuoffice-migration.yml')
const workflow = readFileSync(workflowPath, 'utf8')

function extractJobBuildScript(jobName) {
  const jobMarker = `\n  ${jobName}:\n`
  const jobStart = workflow.indexOf(jobMarker)
  assert.notEqual(jobStart, -1, `job ${jobName} not found`)
  const stepMarker = '- name: Candidate and next builds\n'
  const stepStart = workflow.indexOf(stepMarker, jobStart)
  assert.notEqual(stepStart, -1, `${jobName} Candidate and next builds step not found`)
  const runMarker = '        run: |\n'
  const runStart = workflow.indexOf(runMarker, stepStart)
  assert.notEqual(runStart, -1, `${jobName} run block not found`)
  const lines = []
  for (const line of workflow.slice(runStart + runMarker.length).split('\n')) {
    if (line.startsWith('          ')) lines.push(line.slice(10))
    else if (line === '') lines.push('')
    else break
  }
  return lines.join('\n')
}

test('Candidate and next builds scripts avoid Bash 3.2 empty-array unbound variable expansion', () => {
  for (const job of ['windows', 'mac']) {
    const script = extractJobBuildScript(job)
    assert.doesNotMatch(
      script,
      /\bmore=\(\)/,
      `${job} must not initialize an empty array expanded under set -u (breaks macOS Bash 3.2)`,
    )
    assert.match(script, /patterns=\(--pattern "\$name"\)/)
  }
})

test('mac Candidate and next builds script succeeds under /bin/bash for both REAL_FEED=false and REAL_FEED=true', (t) => {
  if (process.platform === 'win32') return
  const script = extractJobBuildScript('mac')
  for (const realFeed of ['false', 'true']) {
    const root = mkdtempSync(join(tmpdir(), 'seuoffice-mig-wf-'))
    t.after(() => rmSync(root, { recursive: true, force: true }))
    const bin = join(root, 'bin')
    const runnerTemp = join(root, 'temp')
    const ghOutput = join(root, 'github-output')
    const ghCalls = join(root, 'gh-calls.log')
    mkdirSync(bin)
    mkdirSync(runnerTemp)
    writeFileSync(ghOutput, '')
    writeFileSync(ghCalls, '')

    // Stub `gh release download` to record invocations and create requested files.
    const ghStub = join(bin, 'gh')
    writeFileSync(
      ghStub,
      `#!/bin/sh
set -eu
printf '%s\\n' "$*" >> "${ghCalls}"
dir=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dir) dir="$2"; shift 2 ;;
    --pattern) touch "$dir/$2"; shift 2 ;;
    *) shift ;;
  esac
done
`,
    )
    chmodSync(ghStub, 0o755)

    const result = spawnSync('/bin/bash', ['-c', script], {
      encoding: 'utf8',
      env: {
        ...process.env,
        PATH: `${bin}:${process.env.PATH ?? ''}`,
        RUNNER_TEMP: runnerTemp,
        GITHUB_OUTPUT: ghOutput,
        TO_RUN: '',
        TO_VERSION: '',
        TO_SOURCE_SHA: '',
        NEXT_RUN: '',
        NEXT_VERSION: '',
        NEXT_SOURCE_SHA: '',
        TO_RELEASE: 'v0.12.60',
        NEXT_RELEASE: 'v0.12.61',
        REAL_FEED: realFeed,
      },
    })
    assert.equal(
      result.status,
      0,
      `mac build step failed with REAL_FEED=${realFeed}:\n${result.stderr}`,
    )

    const outputs = readFileSync(ghOutput, 'utf8')
    assert.match(outputs, /to=.*\/to\/SeuOffice-0\.12\.60-arm64-mac\.zip/)
    assert.match(outputs, /to_version=0\.12\.60/)
    assert.match(outputs, /next=.*\/next\/SeuOffice-0\.12\.61-arm64-mac\.zip/)
    assert.match(outputs, /next_version=0\.12\.61/)

    const calls = readFileSync(ghCalls, 'utf8')
    if (realFeed === 'true') {
      assert.match(outputs, /to_yml=.*\/to\/latest-mac\.yml/)
      assert.match(outputs, /next_yml=.*\/next\/latest-mac\.yml/)
      assert.match(calls, /--pattern SeuOffice-0\.12\.60-arm64-mac\.zip\.blockmap/)
      assert.match(calls, /--pattern latest-mac\.yml/)
    } else {
      assert.doesNotMatch(outputs, /to_yml=/)
      assert.doesNotMatch(calls, /blockmap|latest-mac\.yml/)
    }
  }
})
