// How an export of this package reaches the Rust EPUB engine (crates/epub-engine
// through crates/office-wasm, epub_api*.rs): `epub.<name>` with the arguments
// positionally, through the loader's `invoke` codec. Every call carries the
// host steps in callback slot 0 (host-steps.ts), which the engine asks for
// parse5's HTML reading. An engine refusal comes back as the class the engine
// names (RangeError, TypeError, or an Error).
import { engineInvoke, engineReady } from '@seuoffice/engine-wasm'
import { epubHostStep } from './host-steps'

/** One export of the engine: its answer to the arguments. */
export function callEpub<T>(fn: string, args: readonly unknown[]): T {
  if (!engineReady()) {
    throw new Error(
      'the EPUB engine is not started: initEpubEngineSync(bytes) or await initEpubEngine(url) once before the first call; under the `node` export condition it starts itself',
    )
  }
  return engineInvoke(fn, args, {
    fnPrefix: 'epub.',
    extraCallbacks: { 0: epubHostStep },
  }) as T
}

/** `callEpub` where the engine answers `null` for the TypeScript's `undefined`. */
export function callEpubOptional<T>(fn: string, args: readonly unknown[]): T | undefined {
  const value = callEpub<T | null>(fn, args)
  return value === null ? undefined : value
}
