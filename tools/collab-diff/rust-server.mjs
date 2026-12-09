/**
 * Starts crates/collab-server's binary on a free port and stops it. The
 * binary is the one `npm run build` makes, or COLLAB_SERVER_BIN.
 */
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..')
const EXE = process.platform === 'win32' ? '.exe' : ''

export function serverBinary() {
  const bin =
    process.env.COLLAB_SERVER_BIN ??
    join(ROOT, 'crates', 'target', 'debug', `seuoffice-collab-server${EXE}`)
  if (!existsSync(bin)) {
    throw new Error(`no ${bin}: run npm --prefix tools/collab-diff run build first`)
  }
  return bin
}

/** `args`: extra command line flags (limits). Resolves with its ws:// base URL. */
export function startRustServer(args = []) {
  const child = spawn(serverBinary(), ['--dev-query-auth', '--listen', '127.0.0.1:0', ...args], {
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  return new Promise((resolveStart, rejectStart) => {
    let out = ''
    child.once('error', rejectStart)
    child.once('exit', (code) => rejectStart(new Error(`the server exited with ${code}`)))
    child.stdout.setEncoding('utf8')
    child.stdout.on('data', (chunk) => {
      out += chunk
      const found = /listening on (\S+)/.exec(out)
      if (!found) return
      child.stdout.removeAllListeners('data')
      child.stdout.resume()
      resolveStart({
        url: `ws://${found[1]}/collab`,
        stop: () =>
          new Promise((done) => {
            child.removeAllListeners('exit')
            child.once('exit', () => done())
            child.kill()
          }),
      })
    })
  })
}

/** The query string that names the principal of a socket (`--dev-query-auth`) */
export function principalQuery({ documentId, userId, name, canEdit, fileHash }) {
  const query = new URLSearchParams({
    doc: documentId,
    user: userId,
    name,
    edit: canEdit ? '1' : '0',
  })
  if (fileHash !== undefined) query.set('fileHash', fileHash)
  return query.toString()
}
