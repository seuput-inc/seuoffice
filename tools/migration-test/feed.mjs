// A local update feed and isolated GitHub HTTPS CONNECT proxy for the
// migration test (docs/seuoffice/3단계-넘어가기-시험.md).
//
//   node feed.mjs make           --file <installer.exe | app.zip> --version <v> --out <dir> [--yml <release latest*.yml>]
//   node feed.mjs serve          --dir <dir> --port <port>
//   node feed.mjs proxy          --dir <dir> --port <port> --version <v> --cert <pem> --key <pem> [--repo <owner/repo>] [--prev-version <pv> --prev-dir <pdir>]
//   node feed.mjs verify-yml-log --log <feed.log> --yml <channel.yml> [--expected-url-prefix <url-prefix>]
//   node feed.mjs point          --resources <installed app's resources dir> --url <feed url>
//
// make: copies the file (and its .blockmap, when one is beside it) and writes
// the channel files electron-updater reads (latest.yml and stable.yml for an
// .exe, latest-mac.yml and stable-mac.yml for a .zip), so a build of either
// channel finds it. With --yml the release's own latest*.yml / stable*.yml is
// served unchanged (after checking it describes the file byte for byte), so a
// published or candidate release is offered exactly as GitHub offers it.
// serve: answers a single byte range with 206, so a block-map download takes
// only the changed blocks; completed GET transfers are logged only on response
// finish (writableEnded && !aborted) with actual streamed bytes.
// proxy: isolated loopback HTTPS CONNECT proxy for unmodified candidates so
// original GitHub provider URLs (github.com / api.github.com) are served and
// observed without rewriting app-update.yml or re-signing macOS bundles.
// verify-yml-log: proves from the server/proxy log that the exact channel YML
// completed transfer over HTTP(S) with matching byte size, SHA-256, and URL.
// point: rewrites resources/app-update.yml to the generic provider at <url>,
// keeping the other keys (the channel, the cache folder name). On macOS the
// bundle must be signed again afterwards (the scripts do it).

import { createHash } from 'node:crypto'
import {
  copyFileSync,
  createReadStream,
  existsSync,
  readFileSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import { createServer } from 'node:http'
import { basename, join, normalize } from 'node:path'
import { TLSSocket } from 'node:tls'
import { parseArgs } from 'node:util'

const [command, ...rest] = process.argv.slice(2)
const { values } = parseArgs({
  args: rest,
  options: {
    file: { type: 'string' },
    version: { type: 'string' },
    out: { type: 'string' },
    dir: { type: 'string' },
    port: { type: 'string', default: '8765' },
    resources: { type: 'string' },
    url: { type: 'string' },
    yml: { type: 'string' },
    repo: { type: 'string', default: 'seuput-inc/seuoffice' },
    cert: { type: 'string' },
    key: { type: 'string' },
    'prev-version': { type: 'string' },
    'prev-dir': { type: 'string' },
    log: { type: 'string' },
    'expected-url-prefix': { type: 'string' },
  },
})

function need(name) {
  if (!values[name]) throw new Error(`--${name} is required for ${command}`)
  return values[name]
}

function sha256Hex(filePath) {
  return createHash('sha256').update(readFileSync(filePath)).digest('hex')
}

function streamFileResponse({ req, res, filePath, pathname, isHead, rangeHeader, servedUrl }) {
  const size = statSync(filePath).size
  // one range only: several (electron-updater's generic provider asks for
  // up to 1000 at once) get the whole file, which makes it download fully
  const range = /^bytes=(\d+)-(\d+)$/.exec(rangeHeader ?? '')
  const isRange = Boolean(range && Number(range[2]) < size && Number(range[1]) <= Number(range[2]))
  const start = isRange ? Number(range[1]) : 0
  const end = isRange ? Number(range[2]) : size - 1
  const expectedBytes = isRange ? end - start + 1 : size

  if (isHead) {
    if (isRange) {
      console.log(req.method, pathname, 'head-range', start, end)
      res.writeHead(206, {
        'content-length': expectedBytes,
        'content-range': `bytes ${start}-${end}/${size}`,
        'accept-ranges': 'bytes',
      })
    } else {
      console.log(req.method, pathname, 'head', size)
      res.writeHead(200, { 'content-length': size, 'accept-ranges': 'bytes' })
    }
    res.end()
    return
  }

  if (isRange) {
    res.writeHead(206, {
      'content-length': expectedBytes,
      'content-range': `bytes ${start}-${end}/${size}`,
      'accept-ranges': 'bytes',
    })
  } else {
    res.writeHead(200, { 'content-length': size, 'accept-ranges': 'bytes' })
  }

  // Read the (empty) request body to its end. Node destroys an unread request
  // with its socket when the client closes, so a client that closed right
  // after it had every byte, before the response's final write completed,
  // turned a complete transfer into an aborted one.
  req.resume()
  // Bounded by the last announced byte, the stream ends as soon as that byte is
  // read, without one more read to find the end of the file, so res.end()
  // follows the last chunk before any other I/O is handled.
  const stream = createReadStream(filePath, { start, end: Math.max(start, end) })
  let bytesSent = 0
  let streamEnded = false
  let aborted = false
  let logged = false

  const logAbort = () => {
    aborted = true
    stream.destroy()
    if (logged) return
    logged = true
    if (isRange) {
      console.log(req.method, pathname, 'range', start, end, 'aborted', bytesSent)
    } else {
      console.log(req.method, pathname, 'aborted', bytesSent)
    }
  }

  stream.on('data', (chunk) => {
    bytesSent += chunk.length
  })
  stream.on('end', () => {
    streamEnded = true
  })
  stream.on('error', () => {
    aborted = true
    res.destroy()
    logAbort()
  })
  req.on('aborted', logAbort)
  res.on('error', logAbort)
  res.on('close', () => {
    if (!res.writableEnded || !res.writableFinished || !streamEnded || aborted) {
      logAbort()
    }
  })
  res.on('finish', () => {
    if (logged) return
    if (
      res.writableEnded &&
      !aborted &&
      !req.aborted &&
      !res.destroyed &&
      streamEnded &&
      bytesSent === expectedBytes
    ) {
      logged = true
      if (isRange) {
        console.log(req.method, pathname, 'range', start, end, 'bytes', bytesSent)
      } else {
        console.log(req.method, pathname, 'bytes', bytesSent)
        if (pathname.endsWith('.yml')) {
          console.log(
            'CHANNEL_YML_SERVED',
            pathname,
            'url',
            servedUrl,
            'bytes',
            bytesSent,
            'sha256',
            sha256Hex(filePath),
          )
        }
      }
    } else {
      logAbort()
    }
  })
  stream.pipe(res)
}

function escapeXml(text) {
  return text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&apos;')
}

if (command === 'make') {
  const file = need('file')
  const out = need('out')
  const name = basename(file)
  copyFileSync(file, join(out, name))
  if (existsSync(`${file}.blockmap`))
    copyFileSync(`${file}.blockmap`, join(out, `${name}.blockmap`))
  const bytes = readFileSync(file)
  const sha512 = createHash('sha512').update(bytes).digest('base64')
  const suffix = name.endsWith('.zip') ? '-mac' : ''
  if (values.yml) {
    // a release's own channel file, served as published: it must describe
    // exactly this file, or the real updater would not be what is tested
    const published = readFileSync(values.yml, 'utf8')
    const lines = published.split(/\r?\n/)
    const at = lines.findIndex((line) => line.trim() === `- url: ${name}`)
    const entry = at < 0 ? '' : lines.slice(at, at + 3).join('\n')
    if (!lines.includes(`version: ${need('version')}`)) {
      throw new Error(`${values.yml} does not offer version ${values.version}`)
    }
    if (!entry.includes(`sha512: ${sha512}`) || !entry.includes(`size: ${bytes.length}`)) {
      throw new Error(`${values.yml} does not describe ${name} byte for byte`)
    }
    const feedFileName = basename(values.yml)
    if (feedFileName !== `latest${suffix}.yml` && feedFileName !== `stable${suffix}.yml`) {
      throw new Error(
        `expected latest${suffix}.yml or stable${suffix}.yml for ${name}, got ${feedFileName}`,
      )
    }
    writeFileSync(join(out, feedFileName), published)
    console.log(published)
    process.exit(0)
  }
  const yml = [
    `version: ${need('version')}`,
    'files:',
    `  - url: ${name}`,
    `    sha512: ${sha512}`,
    `    size: ${bytes.length}`,
    `path: ${name}`,
    `sha512: ${sha512}`,
    `releaseDate: '${new Date().toISOString()}'`,
    '',
  ].join('\n')
  for (const channel of ['latest', 'stable']) {
    writeFileSync(join(out, `${channel}${suffix}.yml`), yml)
  }
  console.log(yml)
} else if (command === 'serve') {
  const dir = need('dir')
  const port = Number(values.port)
  const baseDir = normalize(dir)
  createServer((req, res) => {
    const pathname = decodeURIComponent(new URL(req.url, 'http://x').pathname)
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      res.writeHead(405).end()
      console.log('405', req.method, pathname)
      return
    }
    const filePath = normalize(join(dir, pathname))
    try {
      if (!filePath.startsWith(baseDir) || !statSync(filePath).isFile()) throw new Error('outside')
    } catch {
      res.writeHead(404).end()
      console.log('404', pathname)
      return
    }
    streamFileResponse({
      req,
      res,
      filePath,
      pathname,
      isHead: req.method === 'HEAD',
      rangeHeader: req.headers.range,
      servedUrl: `http://127.0.0.1:${port}${pathname}`,
    })
  }).listen(port, '127.0.0.1', () => console.log(`feed ${dir} on http://127.0.0.1:${port}/`))
} else if (command === 'proxy') {
  const dir = need('dir')
  const version = need('version')
  const cert = readFileSync(need('cert'))
  const key = readFileSync(need('key'))
  const port = Number(values.port)
  const repo = values.repo
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repo)) {
    throw new Error(`invalid --repo: ${repo}`)
  }
  const tag = `v${version}`
  const prevVersion = values['prev-version'] || ''
  const prevTag = prevVersion ? `v${prevVersion}` : ''
  const prevDir = values['prev-dir'] || ''
  const downloadPrefix = `/${repo}/releases/download/${tag}/`
  const prevDownloadPrefix = prevTag ? `/${repo}/releases/download/${prevTag}/` : ''
  const atomBody = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<feed xmlns="http://www.w3.org/2005/Atom">',
    `  <id>tag:github.com,2008:https://github.com/${escapeXml(repo)}/releases</id>`,
    `  <title>Release notes from ${escapeXml(repo)}</title>`,
    `  <updated>${new Date().toISOString()}</updated>`,
    '  <entry>',
    `    <id>tag:github.com,2008:Repository/0/${escapeXml(tag)}</id>`,
    `    <updated>${new Date().toISOString()}</updated>`,
    `    <link rel="alternate" type="text/html" href="https://github.com/${escapeXml(repo)}/releases/tag/${escapeXml(tag)}"/>`,
    `    <title>${escapeXml(tag)}</title>`,
    `    <content type="html">&lt;p&gt;Candidate ${escapeXml(tag)}&lt;/p&gt;</content>`,
    '  </entry>',
    '</feed>',
    '',
  ].join('\n')

  const resolveSafeFile = (baseDir, fileName) => {
    if (!baseDir || !fileName || basename(fileName) !== fileName) return null
    const candidate = join(baseDir, fileName)
    if (!existsSync(candidate) || !statSync(candidate).isFile()) return null
    return candidate
  }

  const innerServer = createServer((req, res) => {
    const parsedUrl = new URL(req.url, 'https://github.com')
    const pathname = decodeURIComponent(parsedUrl.pathname)
    const search = parsedUrl.search || ''
    const isHead = req.method === 'HEAD'
    if (req.method !== 'GET' && !isHead) {
      res.writeHead(405).end()
      console.log('405', req.method, pathname)
      return
    }
    // Older Electron releases (such as v0.12.15 before the repo moved to seuput-inc)
    // request /SeuPut0705/seuoffice/...; mirror GitHub's 301 transfer redirect to the
    // canonical repository URL so both latest and stable channel hops resolve cleanly.
    if (repo.toLowerCase() === 'seuput-inc/seuoffice') {
      const legacyWeb = /^\/seuput0705\/seuoffice(\/.*)$/i.exec(pathname)
      if (legacyWeb) {
        const location = `https://github.com/${repo}${legacyWeb[1]}${search}`
        res.writeHead(301, { location, 'content-length': 0 })
        console.log('PROXY_REDIRECT', req.method, pathname, 301, location)
        res.end()
        return
      }
      const legacyApi = /^\/repos\/seuput0705\/seuoffice(\/.*)$/i.exec(pathname)
      if (legacyApi) {
        const location = `https://api.github.com/repos/${repo}${legacyApi[1]}${search}`
        res.writeHead(301, { location, 'content-length': 0 })
        console.log('PROXY_REDIRECT', req.method, pathname, 301, location)
        res.end()
        return
      }
    }
    if (pathname === `/${repo}/releases.atom`) {
      const body = Buffer.from(atomBody, 'utf8')
      res.writeHead(200, {
        'content-type': 'application/atom+xml; charset=utf-8',
        'content-length': body.length,
      })
      console.log('PROXY_FEED', req.method, pathname, 200)
      res.end(isHead ? undefined : body)
      return
    }
    if (pathname === `/${repo}/releases/latest`) {
      if ((req.headers.accept ?? '').includes('application/json')) {
        const body = Buffer.from(JSON.stringify({ tag_name: tag }), 'utf8')
        res.writeHead(200, {
          'content-type': 'application/json; charset=utf-8',
          'content-length': body.length,
        })
        console.log('PROXY_FEED', req.method, pathname, 200)
        res.end(isHead ? undefined : body)
      } else {
        const location = `https://github.com/${repo}/releases/tag/${tag}`
        res.writeHead(302, { location, 'content-length': 0 })
        console.log('PROXY_FEED', req.method, pathname, 302, location)
        res.end()
      }
      return
    }
    if (pathname === `/${repo}/releases/tag/${tag}`) {
      const body = Buffer.from(`<!doctype html><title>${escapeXml(tag)}</title>`, 'utf8')
      res.writeHead(200, {
        'content-type': 'text/html; charset=utf-8',
        'content-length': body.length,
      })
      console.log('PROXY_FEED', req.method, pathname, 200)
      res.end(isHead ? undefined : body)
      return
    }
    if (pathname === `/repos/${repo}/releases/latest`) {
      const body = Buffer.from(
        JSON.stringify({ tag_name: tag, prerelease: false, draft: false }),
        'utf8',
      )
      res.writeHead(200, {
        'content-type': 'application/json; charset=utf-8',
        'content-length': body.length,
      })
      console.log('PROXY_FEED', req.method, pathname, 200)
      res.end(isHead ? undefined : body)
      return
    }
    if (pathname === `/repos/${repo}/releases`) {
      const body = Buffer.from(
        JSON.stringify([{ tag_name: tag, prerelease: false, draft: false }]),
        'utf8',
      )
      res.writeHead(200, {
        'content-type': 'application/json; charset=utf-8',
        'content-length': body.length,
      })
      console.log('PROXY_FEED', req.method, pathname, 200)
      res.end(isHead ? undefined : body)
      return
    }
    if (pathname.startsWith(downloadPrefix)) {
      const fileName = pathname.slice(downloadPrefix.length)
      const filePath = resolveSafeFile(dir, fileName)
      if (!filePath) {
        res.writeHead(404).end()
        console.log('404', pathname)
        return
      }
      streamFileResponse({
        req,
        res,
        filePath,
        pathname: `/${fileName}`,
        isHead,
        rangeHeader: req.headers.range,
        servedUrl: `https://github.com${pathname}`,
      })
      return
    }
    if (prevDownloadPrefix && pathname.startsWith(prevDownloadPrefix)) {
      const fileName = pathname.slice(prevDownloadPrefix.length)
      const filePath =
        resolveSafeFile(prevDir, fileName) ||
        (fileName.endsWith('.blockmap') ? resolveSafeFile(dir, fileName) : null)
      if (!filePath) {
        res.writeHead(404).end()
        console.log('404', pathname)
        return
      }
      streamFileResponse({
        req,
        res,
        filePath,
        pathname: `/${fileName}`,
        isHead,
        rangeHeader: req.headers.range,
        servedUrl: `https://github.com${pathname}`,
      })
      return
    }
    res.writeHead(404).end()
    console.log('404', pathname)
  })

  const allowedTargets = new Set(['github.com:443', 'api.github.com:443'])
  const proxyServer = createServer((req, res) => {
    const pathname = new URL(req.url, 'http://127.0.0.1').pathname
    if (req.method === 'GET' && pathname === '/__health') {
      res.writeHead(200, { 'content-type': 'text/plain' }).end('ok\n')
      return
    }
    res.writeHead(403, { 'content-type': 'text/plain' }).end('forbidden\n')
    console.log('PROXY_DENY', req.method, req.url)
  })

  proxyServer.on('connect', (req, clientSocket, head) => {
    const target = String(req.url || '').toLowerCase()
    if (!allowedTargets.has(target)) {
      console.log('PROXY_DENY', 'CONNECT', target)
      clientSocket.write('HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n')
      clientSocket.destroy()
      return
    }
    clientSocket.on('error', () => {})
    clientSocket.write('HTTP/1.1 200 Connection Established\r\n\r\n')
    if (head && head.length > 0) {
      clientSocket.unshift(head)
    }
    const tlsSocket = new TLSSocket(clientSocket, { isServer: true, key, cert })
    tlsSocket.on('error', () => clientSocket.destroy())
    innerServer.emit('connection', tlsSocket)
  })

  proxyServer.listen(port, '127.0.0.1', () =>
    console.log(`proxy ${dir} (${repo} ${tag}) on http://127.0.0.1:${port}/`),
  )
} else if (command === 'verify-yml-log') {
  const logPath = need('log')
  const ymlPath = need('yml')
  const expectedFile = basename(ymlPath)
  const expectedBytes = statSync(ymlPath).size
  const expectedSha256 = sha256Hex(ymlPath)
  const expectedPrefix = values['expected-url-prefix'] || ''
  const lines = readFileSync(logPath, 'utf8').split(/\r?\n/)
  const matches = []
  for (const line of lines) {
    const m = /^CHANNEL_YML_SERVED \/(\S+) url (\S+) bytes (\d+) sha256 ([a-f0-9]{64})$/.exec(line)
    if (!m) continue
    const [, file, servedUrl, bytesStr, digest] = m
    if (file !== expectedFile) continue
    if (Number(bytesStr) !== expectedBytes || digest !== expectedSha256) continue
    if (expectedPrefix && servedUrl !== `${expectedPrefix}${expectedFile}`) continue
    matches.push({ file, url: servedUrl, bytes: Number(bytesStr), sha256: digest })
  }
  if (matches.length === 0) {
    throw new Error(
      `channel YML ${expectedFile} (bytes=${expectedBytes}, sha256=${expectedSha256}${expectedPrefix ? `, url=${expectedPrefix}${expectedFile}` : ''}) was not observed as a completed HTTP transfer in ${logPath}`,
    )
  }
  console.log(
    JSON.stringify({
      verified: true,
      file: matches[0].file,
      url: matches[0].url,
      bytes: matches[0].bytes,
      sha256: matches[0].sha256,
      requests: matches.length,
    }),
  )
} else if (command === 'point') {
  const path = join(need('resources'), 'app-update.yml')
  const replaced = new Set([
    'provider',
    'owner',
    'repo',
    'url',
    'releaseType',
    'private',
    'vPrefixedTagName',
  ])
  const kept = readFileSync(path, 'utf8')
    .split(/\r?\n/)
    .filter((line) => line && !replaced.has(line.split(':')[0].trim()))
  const yml = ['provider: generic', `url: ${need('url')}`, ...kept, ''].join('\n')
  writeFileSync(path, yml)
  console.log(yml)
} else {
  console.error('usage: node feed.mjs make|serve|proxy|verify-yml-log|point ...')
  process.exit(2)
}
