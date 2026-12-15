import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { delimiter, dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { Plugin } from 'vite'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../native/sheet-ops')
const moduleId = 'virtual:sheet-ops'

/** Embed the small reactor so synchronous clipboard events can run even on first use. */
export function sheetOpsWasm(): Plugin {
  return {
    name: 'sheet-ops-wasm',
    resolveId(id) {
      return id === moduleId ? '\0' + id : null
    },
    load(id) {
      if (id !== '\0' + moduleId) return null
      this.addWatchFile(resolve(root, 'Cargo.toml'))
      this.addWatchFile(resolve(root, 'Cargo.lock'))
      // its own sources and the pivot engine's (crates/xlsx-pivot)
      for (const src of [
        resolve(root, 'src'),
        resolve(root, '../../../../crates/xlsx-pivot/src'),
        resolve(root, '../../../../crates/xlsx-save-planner/src'),
        resolve(root, '../../../../crates/file-parse/src'),
      ]) {
        for (const file of readdirSync(src, { recursive: true, encoding: 'utf8' })) {
          if (file.endsWith('.rs')) this.addWatchFile(resolve(src, file))
        }
      }
      // Prefer rustup on machines whose system rustc has no WASI target.
      const env = { ...process.env }
      const rustup = '/opt/homebrew/opt/rustup/bin'
      if (existsSync(rustup)) env.PATH = rustup + delimiter + (env.PATH ?? '')
      execFileSync(
        'cargo',
        ['build', '--locked', '--release', '--target', 'wasm32-wasip1', '--target-dir', 'target'],
        { cwd: root, env, stdio: 'inherit' },
      )
      const wasm = resolve(root, 'target/wasm32-wasip1/release/sheet_ops.wasm')
      return `export default ${JSON.stringify(readFileSync(wasm, 'base64'))}`
    },
  }
}
