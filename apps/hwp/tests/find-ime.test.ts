// @vitest-environment jsdom
import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import ts from 'typescript'
import { expect, it, vi } from 'vitest'
import { applyPatch, patchTargets, STUDIO_PATCHES } from '../scripts/rhwp-patches.mjs'

const core = JSON.parse(
  readFileSync(join(__dirname, '../../../vendor/rhwp-core/package.json'), 'utf8'),
)
const file = join(
  __dirname,
  '../node_modules/.cache/rhwp-studio',
  core.rhwp.tag,
  'rhwp-studio/src/ui/find-dialog.ts',
)

it.skipIf(!existsSync(file))(
  'lets the IME finish before Enter searches or Escape closes the find dialog',
  () => {
    let source = readFileSync(file, 'utf8')
    for (const patch of STUDIO_PATCHES) {
      if (patchTargets(patch, file)) source = applyPatch(patch, source)
    }
    const js = ts.transpileModule(source, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    }).outputText
    const Find = new Function('exports', 'require', js + '\nreturn exports.FindDialog')({}, () => ({
      t: String,
    }))
    const getInputHandler = vi.fn()
    const dialog = new Find({ eventBus: { on: vi.fn() }, getInputHandler }, 'find')
    dialog.show()
    try {
      const text = document.querySelector<HTMLInputElement>('.find-dialog-input')!
      text.value = '한'
      const send = (key: string, init: KeyboardEventInit) =>
        text.dispatchEvent(
          new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true, ...init }),
        )
      expect(send('Enter', { keyCode: 229 })).toBe(true)
      expect(getInputHandler).not.toHaveBeenCalled()
      expect(send('Escape', { isComposing: true })).toBe(true)
      expect(dialog.isOpen()).toBe(true)
      expect(send('Escape', {})).toBe(false)
      expect(dialog.isOpen()).toBe(false)
    } finally {
      dialog.hide()
    }
  },
)
