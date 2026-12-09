/**
 * Lets Node load the TypeScript sources of packages/collab as they are: they
 * import each other as `./x.js`, which this hook maps to `./x.ts` when only
 * the TypeScript file exists. Node strips the types itself.
 */
import { existsSync } from 'node:fs'
import { registerHooks } from 'node:module'
import { fileURLToPath } from 'node:url'

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (
      specifier.startsWith('.') &&
      specifier.endsWith('.js') &&
      context.parentURL?.endsWith('.ts')
    ) {
      const url = new URL(specifier, context.parentURL)
      const ts = new URL(url.href.slice(0, -3) + '.ts')
      if (!existsSync(fileURLToPath(url)) && existsSync(fileURLToPath(ts))) {
        return nextResolve(ts.href, context)
      }
    }
    return nextResolve(specifier, context)
  },
})
