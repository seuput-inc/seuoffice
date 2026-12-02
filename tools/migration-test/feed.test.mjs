import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { request as httpRequest } from 'node:http'
import { request as httpsRequest } from 'node:https'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { connect as tlsConnect } from 'node:tls'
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

    await waitForOutput(
      () => stdout,
      (out) => /^GET \/SeuOffice-Setup-0\.13\.1\.exe range 0 3 (bytes|aborted) 4\n/m.test(out),
      'the end of the range GET',
    )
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

// The server logs a transfer when it sees the transfer end, which can be after
// the client already holds the whole response, so a test waits for the line
// itself instead of sleeping.
async function waitForOutput(read, done, what, timeoutMs = 15_000) {
  const deadline = Date.now() + timeoutMs
  while (!done(read())) {
    if (Date.now() > deadline) throw new Error(`feed output never showed ${what}:\n${read()}`)
    await new Promise((r) => setTimeout(r, 25))
  }
}

// A whole log line that ends the transfer of a channel YML: its proof, or its abort.
function ymlTransferLogged(ymlName) {
  const name = ymlName.replaceAll('.', '\\.')
  return (out) =>
    new RegExp(`^(CHANNEL_YML_SERVED /${name} |GET /${name} aborted ).*\n`, 'm').test(out)
}

async function freePort() {
  return new Promise((resolvePort, rejectPort) => {
    const srv = createServer()
    srv.once('error', rejectPort)
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address()
      srv.close(() => resolvePort(addr.port))
    })
  })
}

async function startFeedProcess(args, readyNeedle) {
  const child = spawn('node', [feed, ...args], {
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let stdout = ''
  let stderr = ''
  child.stdout.on('data', (chunk) => {
    stdout += chunk.toString('utf8')
  })
  child.stderr.on('data', (chunk) => {
    stderr += chunk.toString('utf8')
  })
  await new Promise((resolveReady, rejectReady) => {
    const timer = setTimeout(
      () => rejectReady(new Error(`feed server did not start (${stderr})`)),
      5000,
    )
    const check = () => {
      if (stdout.includes(readyNeedle)) {
        clearTimeout(timer)
        resolveReady()
      }
    }
    child.stdout.on('data', check)
    child.once('exit', (code) => {
      clearTimeout(timer)
      rejectReady(new Error(`feed server exited early (${code}): ${stderr}`))
    })
  })
  return { child, getStdout: () => stdout }
}

function abortedGet(port, path, headers = {}, maxBytes = 65_358) {
  return new Promise((resolveAbort, rejectAbort) => {
    let received = 0
    let done = false
    const finish = () => {
      if (done) return
      done = true
      resolveAbort(received)
    }
    const req = httpRequest({ host: '127.0.0.1', port, path, method: 'GET', headers }, (res) => {
      res.on('data', (chunk) => {
        received += chunk.length
        if (received >= maxBytes || received > 0) {
          req.destroy()
          res.destroy()
          finish()
        }
      })
      res.on('error', finish)
      res.on('close', finish)
    })
    req.on('error', finish)
    req.end()
    setTimeout(() => rejectAbort(new Error('abortedGet timed out')), 5000).unref()
  })
}

test('serve does not count aborted GET responses as completed byte transfers (P1-2)', async (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'feed-abort-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  // Use a payload much larger than loopback TCP buffers so abort happens mid-transfer.
  const largePayload = Buffer.alloc(16 * 1024 * 1024, 0x41)
  const blockmapPayload = Buffer.alloc(16 * 1024 * 1024, 0x42)
  writeFileSync(join(dir, 'SeuOffice-Setup-0.13.1.exe'), largePayload)
  writeFileSync(join(dir, 'SeuOffice-Setup-0.13.1.exe.blockmap'), blockmapPayload)

  const port = await freePort()
  const { child, getStdout } = await startFeedProcess(
    ['serve', '--dir', dir, '--port', String(port)],
    `127.0.0.1:${port}`,
  )
  t.after(() => child.kill())

  const fullAbortedBytes = await abortedGet(port, '/SeuOffice-Setup-0.13.1.exe')
  assert.ok(fullAbortedBytes > 0 && fullAbortedBytes < largePayload.length)

  const rangeAbortedBytes = await abortedGet(port, '/SeuOffice-Setup-0.13.1.exe', {
    Range: `bytes=0-${largePayload.length - 1}`,
  })
  assert.ok(rangeAbortedBytes > 0 && rangeAbortedBytes < largePayload.length)

  const blockmapAbortedBytes = await abortedGet(port, '/SeuOffice-Setup-0.13.1.exe.blockmap')
  assert.ok(blockmapAbortedBytes > 0 && blockmapAbortedBytes < blockmapPayload.length)

  // Now issue one genuinely completed small Range GET (1024 bytes).
  const completed = await fetch(`http://127.0.0.1:${port}/SeuOffice-Setup-0.13.1.exe`, {
    headers: { Range: 'bytes=0-1023' },
  })
  assert.equal(completed.status, 206)
  assert.equal((await completed.arrayBuffer()).byteLength, 1024)

  // Every transfer above has ended in a whole line, completed or aborted.
  await waitForOutput(
    getStdout,
    (out) =>
      [
        /^GET \/SeuOffice-Setup-0\.13\.1\.exe (bytes|aborted) \d+\n/m,
        /^GET \/SeuOffice-Setup-0\.13\.1\.exe range 0 16777215 (bytes|aborted) \d+\n/m,
        /^GET \/SeuOffice-Setup-0\.13\.1\.exe\.blockmap (bytes|aborted) \d+\n/m,
        /^GET \/SeuOffice-Setup-0\.13\.1\.exe range 0 1023 (bytes|aborted) \d+\n/m,
      ].every((re) => re.test(out)),
    'the end of every GET',
  )
  const lines = getStdout().trim().split('\n')

  const completedInstaller = lines.filter((line) =>
    /^GET\s+\/SeuOffice-Setup-0\.13\.1\.exe\s+(range\s+\d+\s+\d+\s+bytes\s+\d+|bytes\s+\d+)$/.test(
      line,
    ),
  )
  const completedBlockmap = lines.filter((line) =>
    /^GET\s+\/SeuOffice-Setup-0\.13\.1\.exe\.blockmap\s+(range\s+\d+\s+\d+\s+bytes\s+\d+|bytes\s+\d+)$/.test(
      line,
    ),
  )
  assert.equal(completedInstaller.length, 1, `unexpected completed lines:\n${lines.join('\n')}`)
  assert.match(completedInstaller[0], /range 0 1023 bytes 1024$/)
  assert.equal(completedBlockmap.length, 0, `aborted blockmap must not count:\n${lines.join('\n')}`)
  assert.ok(
    lines.some((line) => line.startsWith('GET /SeuOffice-Setup-0.13.1.exe aborted ')),
    `expected aborted full-file GET log:\n${lines.join('\n')}`,
  )
  assert.ok(
    lines.some((line) => line.startsWith('GET /SeuOffice-Setup-0.13.1.exe range ')),
    `expected aborted range GET log:\n${lines.join('\n')}`,
  )
})

function httpsOverProxy({ proxyPort, host, path, ca, headers = {} }) {
  return new Promise((resolveRes, rejectRes) => {
    const connectReq = httpRequest({
      host: '127.0.0.1',
      port: proxyPort,
      method: 'CONNECT',
      path: `${host}:443`,
    })
    connectReq.on('connect', (res, socket) => {
      if (res.statusCode !== 200) {
        socket.destroy()
        resolveRes({ status: res.statusCode, headers: res.headers, body: '' })
        return
      }
      const tlsSocket = tlsConnect({ socket, servername: host, ca })
      const innerReq = httpsRequest(
        {
          host,
          port: 443,
          path,
          method: 'GET',
          headers: { host, connection: 'close', ...headers },
          createConnection: () => tlsSocket,
        },
        (innerRes) => {
          const chunks = []
          innerRes.on('data', (c) => chunks.push(c))
          innerRes.on('end', () => {
            resolveRes({
              status: innerRes.statusCode,
              headers: innerRes.headers,
              body: Buffer.concat(chunks).toString('utf8'),
            })
          })
        },
      )
      innerReq.on('error', rejectRes)
      innerReq.end()
    })
    connectReq.on('error', rejectRes)
    connectReq.end()
  })
}

test('proxy serves original GitHub release URLs over TLS CONNECT and verify-yml-log proves served YML hash (P0-1)', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'feed-proxy-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const tlsDir = join(root, 'tls')
  const caKey = join(tlsDir, 'ca.key')
  const caCert = join(tlsDir, 'ca.pem')
  const srvKey = join(tlsDir, 'server.key')
  const srvCsr = join(tlsDir, 'server.csr')
  const srvExt = join(tlsDir, 'server.ext')
  const srvCert = join(tlsDir, 'server.pem')
  const opensslBin =
    process.platform === 'win32' && existsSync('C:\\Program Files\\Git\\usr\\bin\\openssl.exe')
      ? 'C:\\Program Files\\Git\\usr\\bin\\openssl.exe'
      : 'openssl'
  mkdirSync(tlsDir, { recursive: true })
  execFileSync(
    opensslBin,
    [
      'req',
      '-x509',
      '-newkey',
      'rsa:2048',
      '-nodes',
      '-days',
      '1',
      '-subj',
      '/CN=SeuOffice Migration Test CA',
      '-keyout',
      caKey,
      '-out',
      caCert,
    ],
    { stdio: 'pipe' },
  )
  writeFileSync(srvExt, 'subjectAltName=DNS:github.com,DNS:api.github.com\n')
  execFileSync(
    opensslBin,
    [
      'req',
      '-newkey',
      'rsa:2048',
      '-nodes',
      '-subj',
      '/CN=github.com',
      '-keyout',
      srvKey,
      '-out',
      srvCsr,
    ],
    { stdio: 'pipe' },
  )
  execFileSync(
    opensslBin,
    [
      'x509',
      '-req',
      '-in',
      srvCsr,
      '-CA',
      caCert,
      '-CAkey',
      caKey,
      '-CAcreateserial',
      '-days',
      '1',
      '-extfile',
      srvExt,
      '-out',
      srvCert,
    ],
    { stdio: 'pipe' },
  )

  const stableRel = release('0.13.1', Buffer.from('stable-candidate-installer-bytes'), undefined, {
    fileName: 'SeuOffice-Setup-0.13.1-stable.exe',
    ymlName: 'stable.yml',
  })
  t.after(() => rmSync(stableRel.out, { recursive: true, force: true }))
  writeFileSync(`${stableRel.file}.blockmap`, 'new-blockmap-bytes')
  execFileSync('node', [
    feed,
    'make',
    '--file',
    stableRel.file,
    '--version',
    '0.13.1',
    '--out',
    stableRel.out,
    '--yml',
    stableRel.yml,
  ])
  const prevDir = join(root, 'prev')
  mkdirSync(prevDir, { recursive: true })
  writeFileSync(join(prevDir, 'SeuOffice-Setup-0.13.0-stable.exe.blockmap'), 'prev-blockmap-bytes')

  const port = await freePort()
  const { child, getStdout } = await startFeedProcess(
    [
      'proxy',
      '--dir',
      stableRel.out,
      '--port',
      String(port),
      '--version',
      '0.13.1',
      '--repo',
      'seuput-inc/seuoffice',
      '--cert',
      srvCert,
      '--key',
      srvKey,
      '--prev-version',
      '0.13.0',
      '--prev-dir',
      prevDir,
    ],
    `127.0.0.1:${port}`,
  )
  t.after(() => child.kill())

  const ca = readFileSync(caCert)

  // Non-GitHub hosts must be rejected with 403.
  const denied = await httpsOverProxy({
    proxyPort: port,
    host: 'example.com',
    path: '/',
    ca,
  })
  assert.equal(denied.status, 403)

  // releases.atom + releases/latest (302 + JSON)
  const atom = await httpsOverProxy({
    proxyPort: port,
    host: 'github.com',
    path: '/seuput-inc/seuoffice/releases.atom',
    ca,
  })
  assert.equal(atom.status, 200)
  assert.match(atom.body, /releases\/tag\/v0\.13\.1/)

  const latestRedirect = await httpsOverProxy({
    proxyPort: port,
    host: 'github.com',
    path: '/seuput-inc/seuoffice/releases/latest',
    ca,
  })
  assert.equal(latestRedirect.status, 302)
  assert.equal(
    latestRedirect.headers.location,
    'https://github.com/seuput-inc/seuoffice/releases/tag/v0.13.1',
  )

  const latestJson = await httpsOverProxy({
    proxyPort: port,
    host: 'github.com',
    path: '/seuput-inc/seuoffice/releases/latest',
    headers: { Accept: 'application/json' },
    ca,
  })
  assert.equal(latestJson.status, 200)
  assert.deepEqual(JSON.parse(latestJson.body), { tag_name: 'v0.13.1' })

  // Unserved YML must fail verify-yml-log before being fetched.
  const logFile = join(root, 'proxy.log')
  writeFileSync(logFile, getStdout())
  assert.throws(() =>
    execFileSync(
      'node',
      [
        feed,
        'verify-yml-log',
        '--log',
        logFile,
        '--yml',
        stableRel.yml,
        '--expected-url-prefix',
        'https://github.com/seuput-inc/seuoffice/releases/download/v0.13.1/',
      ],
      { stdio: 'pipe' },
    ),
  )

  // Fetch stable.yml, previous blockmap, and range of installer over original GitHub URLs.
  const ymlRes = await httpsOverProxy({
    proxyPort: port,
    host: 'github.com',
    path: '/seuput-inc/seuoffice/releases/download/v0.13.1/stable.yml',
    ca,
  })
  assert.equal(ymlRes.status, 200)
  assert.equal(ymlRes.body, readFileSync(stableRel.yml, 'utf8'))

  const prevBm = await httpsOverProxy({
    proxyPort: port,
    host: 'github.com',
    path: '/seuput-inc/seuoffice/releases/download/v0.13.0/SeuOffice-Setup-0.13.0-stable.exe.blockmap',
    ca,
  })
  assert.equal(prevBm.status, 200)
  assert.equal(prevBm.body, 'prev-blockmap-bytes')

  const rangeRes = await httpsOverProxy({
    proxyPort: port,
    host: 'github.com',
    path: '/seuput-inc/seuoffice/releases/download/v0.13.1/SeuOffice-Setup-0.13.1-stable.exe',
    headers: { Range: 'bytes=0-5' },
    ca,
  })
  assert.equal(rangeRes.status, 206)
  assert.equal(rangeRes.body, 'stable')

  await waitForOutput(getStdout, ymlTransferLogged('stable.yml'), 'the end of the stable.yml GET')
  writeFileSync(logFile, getStdout())

  const verified = JSON.parse(
    execFileSync(
      'node',
      [
        feed,
        'verify-yml-log',
        '--log',
        logFile,
        '--yml',
        stableRel.yml,
        '--expected-url-prefix',
        'https://github.com/seuput-inc/seuoffice/releases/download/v0.13.1/',
      ],
      { encoding: 'utf8' },
    ),
  )
  assert.equal(verified.verified, true)
  assert.equal(verified.file, 'stable.yml')
  assert.equal(
    verified.url,
    'https://github.com/seuput-inc/seuoffice/releases/download/v0.13.1/stable.yml',
  )
  assert.equal(
    verified.sha256,
    createHash('sha256').update(readFileSync(stableRel.yml)).digest('hex'),
  )

  // Tampering the expected YML file must fail hash comparison in verify-yml-log.
  const tamperedYml = join(root, 'stable.yml')
  writeFileSync(tamperedYml, `${readFileSync(stableRel.yml, 'utf8')}# tampered\n`)
  assert.throws(() =>
    execFileSync(
      'node',
      [
        feed,
        'verify-yml-log',
        '--log',
        logFile,
        '--yml',
        tamperedYml,
        '--expected-url-prefix',
        'https://github.com/seuput-inc/seuoffice/releases/download/v0.13.1/',
      ],
      { stdio: 'pipe' },
    ),
  )
})

async function httpsOverProxyFollowRedirects({ proxyPort, host, path, ca, headers = {} }) {
  let curHost = host
  let curPath = path
  const hops = []
  for (let i = 0; i < 5; i++) {
    const res = await httpsOverProxy({
      proxyPort,
      host: curHost,
      path: curPath,
      ca,
      headers,
    })
    hops.push({ host: curHost, path: curPath, status: res.status, location: res.headers.location })
    if (res.status >= 300 && res.status < 400 && res.headers.location) {
      const next = new URL(res.headers.location, `https://${curHost}${curPath}`)
      curHost = next.host
      curPath = `${next.pathname}${next.search}`
      continue
    }
    return { ...res, hops }
  }
  throw new Error('too many redirects')
}

test('proxy redirects legacy /SeuPut0705/seuoffice paths to /seuput-inc/seuoffice for both latest and stable hops (P0-1)', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'feed-legacy-redirect-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const tlsDir = join(root, 'tls')
  const caKey = join(tlsDir, 'ca.key')
  const caCert = join(tlsDir, 'ca.pem')
  const srvKey = join(tlsDir, 'server.key')
  const srvCsr = join(tlsDir, 'server.csr')
  const srvExt = join(tlsDir, 'server.ext')
  const srvCert = join(tlsDir, 'server.pem')
  const opensslBin =
    process.platform === 'win32' && existsSync('C:\\Program Files\\Git\\usr\\bin\\openssl.exe')
      ? 'C:\\Program Files\\Git\\usr\\bin\\openssl.exe'
      : 'openssl'
  mkdirSync(tlsDir, { recursive: true })
  execFileSync(
    opensslBin,
    [
      'req',
      '-x509',
      '-newkey',
      'rsa:2048',
      '-nodes',
      '-days',
      '1',
      '-subj',
      '/CN=SeuOffice Migration Test CA',
      '-keyout',
      caKey,
      '-out',
      caCert,
    ],
    { stdio: 'pipe' },
  )
  writeFileSync(srvExt, 'subjectAltName=DNS:github.com,DNS:api.github.com\n')
  execFileSync(
    opensslBin,
    [
      'req',
      '-newkey',
      'rsa:2048',
      '-nodes',
      '-subj',
      '/CN=github.com',
      '-keyout',
      srvKey,
      '-out',
      srvCsr,
    ],
    { stdio: 'pipe' },
  )
  execFileSync(
    opensslBin,
    [
      'x509',
      '-req',
      '-in',
      srvCsr,
      '-CA',
      caCert,
      '-CAkey',
      caKey,
      '-CAcreateserial',
      '-days',
      '1',
      '-extfile',
      srvExt,
      '-out',
      srvCert,
    ],
    { stdio: 'pipe' },
  )
  const ca = readFileSync(caCert)

  for (const channel of ['latest', 'stable']) {
    const suffix = channel === 'stable' ? '-stable' : ''
    const fileName = `SeuOffice-Setup-0.13.0${suffix}.exe`
    const ymlName = `${channel}.yml`
    const payload = Buffer.from(`candidate-installer-${channel}-bytes`)
    const rel = release('0.13.0', payload, undefined, { fileName, ymlName })
    t.after(() => rmSync(rel.out, { recursive: true, force: true }))
    execFileSync('node', [
      feed,
      'make',
      '--file',
      rel.file,
      '--version',
      '0.13.0',
      '--out',
      rel.out,
      '--yml',
      rel.yml,
    ])

    const port = await freePort()
    const { child, getStdout } = await startFeedProcess(
      [
        'proxy',
        '--dir',
        rel.out,
        '--port',
        String(port),
        '--version',
        '0.13.0',
        '--repo',
        'seuput-inc/seuoffice',
        '--cert',
        srvCert,
        '--key',
        srvKey,
      ],
      `127.0.0.1:${port}`,
    )
    t.after(() => child.kill())

    // Legacy GitHub Atom feed (latest channel lookup)
    const atom = await httpsOverProxyFollowRedirects({
      proxyPort: port,
      host: 'github.com',
      path: '/SeuPut0705/seuoffice/releases.atom',
      ca,
    })
    assert.equal(atom.status, 200)
    assert.equal(atom.hops[0].status, 301)
    assert.equal(atom.hops[0].location, 'https://github.com/seuput-inc/seuoffice/releases.atom')
    assert.match(atom.body, /releases\/tag\/v0\.13\.0/)

    // Legacy /releases/latest (stable channel lookup: both 302 HTML and JSON Accept)
    const latestHtml = await httpsOverProxyFollowRedirects({
      proxyPort: port,
      host: 'github.com',
      path: '/SeuPut0705/seuoffice/releases/latest',
      ca,
    })
    assert.equal(latestHtml.status, 200)
    assert.equal(latestHtml.hops[0].status, 301)
    assert.equal(
      latestHtml.hops[0].location,
      'https://github.com/seuput-inc/seuoffice/releases/latest',
    )
    assert.equal(latestHtml.hops[1].status, 302)
    assert.equal(
      latestHtml.hops[1].location,
      'https://github.com/seuput-inc/seuoffice/releases/tag/v0.13.0',
    )

    const latestApi = await httpsOverProxyFollowRedirects({
      proxyPort: port,
      host: 'api.github.com',
      path: '/repos/SeuPut0705/seuoffice/releases/latest',
      ca,
    })
    assert.equal(latestApi.status, 200)
    assert.equal(latestApi.hops[0].status, 301)
    assert.equal(
      latestApi.hops[0].location,
      'https://api.github.com/repos/seuput-inc/seuoffice/releases/latest',
    )
    assert.equal(JSON.parse(latestApi.body).tag_name, 'v0.13.0')

    // Legacy channel YML download with ?noCache query preserved across 301 redirect
    const ymlRes = await httpsOverProxyFollowRedirects({
      proxyPort: port,
      host: 'github.com',
      path: `/SeuPut0705/seuoffice/releases/download/v0.13.0/${ymlName}?noCache=1`,
      ca,
    })
    assert.equal(ymlRes.status, 200)
    assert.equal(ymlRes.hops[0].status, 301)
    assert.equal(
      ymlRes.hops[0].location,
      `https://github.com/seuput-inc/seuoffice/releases/download/v0.13.0/${ymlName}?noCache=1`,
    )
    assert.equal(ymlRes.body, readFileSync(rel.yml, 'utf8'))

    // Legacy installer payload download
    const binRes = await httpsOverProxyFollowRedirects({
      proxyPort: port,
      host: 'github.com',
      path: `/SeuPut0705/seuoffice/releases/download/v0.13.0/${fileName}`,
      ca,
    })
    assert.equal(binRes.status, 200)
    assert.equal(binRes.hops[0].status, 301)
    assert.equal(binRes.body, payload.toString('utf8'))

    await waitForOutput(getStdout, ymlTransferLogged(ymlName), `the end of the ${ymlName} GET`)
    const logFile = join(root, `proxy-${channel}.log`)
    writeFileSync(logFile, getStdout())
    const verified = JSON.parse(
      execFileSync(
        'node',
        [
          feed,
          'verify-yml-log',
          '--log',
          logFile,
          '--yml',
          rel.yml,
          '--expected-url-prefix',
          'https://github.com/seuput-inc/seuoffice/releases/download/v0.13.0/',
        ],
        { encoding: 'utf8' },
      ),
    )
    assert.equal(verified.verified, true)
    assert.equal(verified.file, ymlName)
    assert.equal(
      verified.url,
      `https://github.com/seuput-inc/seuoffice/releases/download/v0.13.0/${ymlName}`,
    )
    child.kill()
  }
})
