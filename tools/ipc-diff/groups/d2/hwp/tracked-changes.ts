/**
 * `apps/hwp/src/main/tracked-changes.ts` as save-fixes.ts's `prepareOpenedHwp`
 * uses it, for the hwp groups: answers from the case as the Rust fake
 * `HwpEngine::tracked_changes_of` / `without_tracked_changes` do
 * (crates/shell-ipc/d2/src/hwp/mod.rs). Whether the file has tracked changes
 * was answered when its container was read (compound-file.ts beside this one,
 * which marks the container); taking them out answers here.
 */
import { appRequire, world } from './common.ts'
import { TRACKED } from './compound-file.ts'
import type * as Hwp5File from '../../../../../apps/hwp/src/main/hwp5-file.ts'

type Container = Parameters<typeof Hwp5File.openHwpFromContainer>[0]
type OpenedHwp = NonNullable<ReturnType<typeof Hwp5File.openHwp>>

/** A header copy when the container was read as one with tracked changes, else null */
export function trackedHeaderOf(cfb: Container): Buffer | null {
  return (cfb as unknown as Record<symbol, unknown>)[TRACKED] === true ? Buffer.alloc(40) : null
}

/**
 * The case's plain document, with the handle the real module verifies it by
 * (null for bytes that are no HWP 5 file); null when the case says the
 * changes cannot be taken out
 */
export function stripTrackedFromContainer(
  _cfb: Container,
  _header: Buffer,
): { bytes: Uint8Array; opened: OpenedHwp | null } | null {
  const w = world()
  w.log.push(['withoutTrackedChanges'])
  const a = w.answers.next('without_tracked_changes')
  if (typeof a !== 'string') return null
  const bytes = new Uint8Array(Buffer.from(a, 'utf8'))
  let opened: OpenedHwp | null
  try {
    opened = (appRequire('./hwp5-file') as typeof Hwp5File).openHwp(bytes)
  } catch {
    opened = null
  }
  return { bytes, opened }
}
