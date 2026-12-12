import assert from 'node:assert/strict'
import childProcess from 'node:child_process'
import { syncBuiltinESMExports } from 'node:module'
import { test } from 'node:test'

// Ask the CLI which checks it would launch. Use the real Cargo membership
// metadata but never run a build or change the working tree for this test.
async function cargoChecks(t, files) {
  const checks = []
  const spawn = childProcess.spawnSync
  const cwd = process.cwd()
  t.mock.method(childProcess, 'spawnSync', (command, args, options) => {
    if (command === 'git') {
      if (args[0] === 'rev-parse') return spawn(command, args, options)
      if (args[0] === 'merge-base') return { status: 0, stdout: 'HEAD' }
      return { status: 0, stdout: args[0] === 'diff' ? files.join('\n') : '' }
    }
    if (command === 'cargo') {
      if (args[0] === 'metadata') return spawn(command, args, options)
      checks.push(args)
    }
    return { status: 0 }
  })
  syncBuiltinESMExports()
  try {
    await import(`./prepush.mjs?case=${encodeURIComponent(t.name)}`)
  } finally {
    process.chdir(cwd)
    t.mock.restoreAll()
    syncBuiltinESMExports()
  }
  return checks
}

const shellFile = 'crates/shell/src/main.rs'

test('a shell-only edit checks formatting in its own workspace without building sibling crates', async (t) => {
  const checks = await cargoChecks(t, [shellFile])
  assert.deepEqual(
    checks.map(([command]) => command),
    ['fmt'],
  )
  assert.ok(checks[0].includes('crates/shell/Cargo.toml'))
  assert.ok(checks[0].includes('--check'))
})

test('a mixed edit keeps clippy and tests scoped to the changed workspace member', async (t) => {
  const checks = await cargoChecks(t, [shellFile, 'crates/shell-core/Cargo.toml'])
  for (const command of ['clippy', 'test']) {
    const args = checks.find(([name]) => name === command)
    assert.ok(args.includes('shell-core'))
    assert.ok(!args.includes('--workspace'))
  }
})

test('changes to shared dependencies still check the full workspace', async (t) => {
  const checks = await cargoChecks(t, [shellFile, 'crates/vendor/regress/Cargo.toml'])
  for (const command of ['clippy', 'test']) {
    assert.ok(checks.find(([name]) => name === command).includes('--workspace'))
  }
})
