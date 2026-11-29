import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { parseTargets } from './targets.mjs'

const feed = new URL('feed.mjs', import.meta.url).pathname
const sha = (b) => createHash('sha512').update(b).digest('base64')

function release(
  version,
  bytes,
  sha512 = sha(bytes),
  { fileName = `SeuOffice-Setup-${version}.exe`, ymlName = 'latest.yml' } = {},
) {
  const dir = mkdtempSync(join(tmpdir(), 'feed-'))
  const file = join(dir, fileName)
  writeFileSync(file, bytes)
  const yml = join(dir, ymlName)
  writeFileSync(
    yml,
    `version: ${version}\nfiles:\n  - url: ${fileName}\n    sha512: ${sha512}\n    size: ${bytes.length}\npath: ${fileName}\nsha512: ${sha512}\n`,
  )
  const out = mkdtempSync(join(tmpdir(), 'feed-out-'))
  return { file, yml, out }
}

test('--yml serves the published channel file unchanged under its exact channel filename', () => {
  const latest = release('0.12.43', Buffer.from('installer'))
  execFileSync('node', [
    feed,
    'make',
    '--file',
    latest.file,
    '--version',
    '0.12.43',
    '--out',
    latest.out,
    '--yml',
    latest.yml,
  ])
  assert.equal(
    readFileSync(join(latest.out, 'latest.yml'), 'utf8'),
    readFileSync(latest.yml, 'utf8'),
  )

  const stableWin = release('0.12.43', Buffer.from('stable-win-installer'), undefined, {
    fileName: 'SeuOffice-Setup-0.12.43-stable.exe',
    ymlName: 'stable.yml',
  })
  execFileSync('node', [
    feed,
    'make',
    '--file',
    stableWin.file,
    '--version',
    '0.12.43',
    '--out',
    stableWin.out,
    '--yml',
    stableWin.yml,
  ])
  assert.equal(
    readFileSync(join(stableWin.out, 'stable.yml'), 'utf8'),
    readFileSync(stableWin.yml, 'utf8'),
  )
  assert.equal(existsSync(join(stableWin.out, 'latest.yml')), false)

  const stableMac = release('0.12.43', Buffer.from('stable-mac-zip'), undefined, {
    fileName: 'SeuOffice-0.12.43-arm64-mac-stable.zip',
    ymlName: 'stable-mac.yml',
  })
  execFileSync('node', [
    feed,
    'make',
    '--file',
    stableMac.file,
    '--version',
    '0.12.43',
    '--out',
    stableMac.out,
    '--yml',
    stableMac.yml,
  ])
  assert.equal(
    readFileSync(join(stableMac.out, 'stable-mac.yml'), 'utf8'),
    readFileSync(stableMac.yml, 'utf8'),
  )
  assert.equal(existsSync(join(stableMac.out, 'latest-mac.yml')), false)
})

test('serve logs HEAD requests separately from GET byte transfers', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'feed-serve-'))
  writeFileSync(join(dir, 'SeuOffice-Setup-0.13.1.exe'), '0123456789abcdef')
  writeFileSync(join(dir, 'SeuOffice-Setup-0.13.1.exe.blockmap'), 'blockmap-payload')

  const port = await new Promise((resolvePort, rejectPort) => {
    const srv = createServer()
    srv.once('error', rejectPort)
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address()
      srv.close(() => resolvePort(addr.port))
    })
  })

  const child = spawn('node', [feed, 'serve', '--dir', dir, '--port', String(port)], {
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let stdout = ''
  child.stdout.on('data', (chunk) => {
    stdout += chunk.toString('utf8')
  })

  try {
    await new Promise((resolveReady, rejectReady) => {
      const timer = setTimeout(() => rejectReady(new Error('feed server did not start')), 5000)
      child.stdout.on('data', () => {
        if (stdout.includes(`127.0.0.1:${port}`)) {
          clearTimeout(timer)
          resolveReady()
        }
      })
      child.once('exit', (code) => {
        clearTimeout(timer)
        rejectReady(new Error(`feed server exited early (${code})`))
      })
    })

    const headFull = await fetch(`http://127.0.0.1:${port}/SeuOffice-Setup-0.13.1.exe`, {
      method: 'HEAD',
    })
    assert.equal(headFull.status, 200)
    const headRange = await fetch(`http://127.0.0.1:${port}/SeuOffice-Setup-0.13.1.exe`, {
      method: 'HEAD',
      headers: { Range: 'bytes=0-3' },
    })
    assert.equal(headRange.status, 206)
    const headBlockmap = await fetch(
      `http://127.0.0.1:${port}/SeuOffice-Setup-0.13.1.exe.blockmap`,
      { method: 'HEAD' },
    )
    assert.equal(headBlockmap.status, 200)
    const getBlockmap = await fetch(`http://127.0.0.1:${port}/SeuOffice-Setup-0.13.1.exe.blockmap`)
    assert.equal(getBlockmap.status, 200)
    assert.equal(await getBlockmap.text(), 'blockmap-payload')
    const getRange = await fetch(`http://127.0.0.1:${port}/SeuOffice-Setup-0.13.1.exe`, {
      headers: { Range: 'bytes=0-3' },
    })
    assert.equal(getRange.status, 206)
    assert.equal(await getRange.text(), '0123')

    const lines = stdout.trim().split('\n')
    const getInstallerLines = lines.filter((line) =>
      /^GET\s+\/SeuOffice-Setup-0\.13\.1\.exe\s+(range\s+\d+\s+\d+\s+bytes\s+\d+|bytes\s+\d+)$/.test(
        line,
      ),
    )
    const getBlockmapLines = lines.filter((line) =>
      /^GET\s+\/SeuOffice-Setup-0\.13\.1\.exe\.blockmap\s+(range\s+\d+\s+\d+\s+bytes\s+\d+|bytes\s+\d+)$/.test(
        line,
      ),
    )
    assert.equal(getInstallerLines.length, 1)
    assert.match(getInstallerLines[0], /range 0 3 bytes 4$/)
    assert.equal(getBlockmapLines.length, 1)
    assert.match(getBlockmapLines[0], /bytes 16$/)
    assert.ok(lines.some((line) => line.startsWith('HEAD /SeuOffice-Setup-0.13.1.exe head ')))
    assert.ok(lines.some((line) => line.startsWith('HEAD /SeuOffice-Setup-0.13.1.exe head-range ')))
  } finally {
    child.kill()
  }
})

test('--yml refuses a file the published channel file does not describe', () => {
  const r = release('0.12.43', Buffer.from('installer'), 'AAAA')
  assert.throws(() =>
    execFileSync(
      'node',
      [feed, 'make', '--file', r.file, '--version', '0.12.43', '--out', r.out, '--yml', r.yml],
      {
        stdio: 'pipe',
      },
    ),
  )
})

test('--yml refuses another version', () => {
  const r = release('0.12.43', Buffer.from('installer'))
  assert.throws(() =>
    execFileSync(
      'node',
      [feed, 'make', '--file', r.file, '--version', '0.12.44', '--out', r.out, '--yml', r.yml],
      {
        stdio: 'pipe',
      },
    ),
  )
})

test('targets', () => {
  assert.deepEqual(parseTargets('{"from":["v0.12.42"],"to_tag":"v0.12.43"}'), {
    from: 'v0.12.42',
    to_tag: 'v0.12.43',
    next_tag: '',
    faults: '',
  })
  assert.throws(() => parseTargets('{"to_tag":"0.12.43"}'))
  assert.throws(() => parseTargets('{"next_tag":"v0.12.44"}'))
  assert.throws(() => parseTargets('{"faults":["boom"]}'))
})
