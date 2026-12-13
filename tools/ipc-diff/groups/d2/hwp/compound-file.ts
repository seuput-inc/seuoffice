/**
 * `@seuoffice/compound-file` for the Hangul editor's main files in the hwp
 * groups. The container read that save-fixes.ts's `prepareOpenedHwp` makes of
 * an opened `.hwp` is where the Rust fake `HwpEngine::tracked_changes_of`
 * (crates/shell-ipc/d2/src/hwp/mod.rs) is asked, and its answer decides what
 * the read gives: `unreadable`, the gate refuses the file (the read throws);
 * otherwise the container (an empty one where the bytes are none), marked when
 * the answer is `tracked` so that tracked-changes.ts beside this one finds the
 * record of changes in it. Every other read (hwp5-file.ts's `openHwp`) is the
 * real one.
 *
 * The CommonJS loader resolves a package once per folder of the importing
 * files, so this module stands for the package in the whole folder and tells
 * its callers apart by the frame that called it.
 */
import * as real from '../../../../../packages/compound-file/src/index.ts'
import { world } from './common.ts'

export * from '../../../../../packages/compound-file/src/index.ts'

/** the mark of a container read as one with tracked changes */
export const TRACKED = Symbol.for('ipc-diff.d2.hwp.tracked')

type Container = ReturnType<typeof real.readCompoundFile>

/** whether the read was asked by `prepareOpenedHwp` itself */
function readForOpen(): boolean {
  const caller = new Error().stack?.split('\n')[3] ?? ''
  return /\bprepareOpenedHwp\b/.test(caller)
}

export function readCompoundFile(file: Uint8Array): Container {
  if (!readForOpen()) return real.readCompoundFile(file)
  const w = world()
  w.log.push(['trackedChangesOf'])
  const a = w.answers.next('tracked_changes_of')
  if (a === 'unreadable') throw new Error('compound file: unreadable')
  let cfb: Container
  try {
    cfb = real.readCompoundFile(file)
  } catch {
    cfb = { FullPaths: [], FileIndex: [] } as unknown as Container
  }
  ;(cfb as unknown as Record<symbol, boolean>)[TRACKED] = a === 'tracked'
  return cfb
}
