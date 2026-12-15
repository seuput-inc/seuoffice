// Starting the wasm engine behind this package (the loader is
// @seuoffice/engine-wasm, one instance shared with the other engine bindings).
// Under the `node` export condition the package starts it by itself; an
// Electron main or the terminal command starts it from its bundled asset; a
// page awaits `initEpubEngine(url)` once before the first call
// (`@seuoffice/epub-engine/engine-url` is the URL the bundler emits).
import { engineReady, initEngine, initEngineSync } from '@seuoffice/engine-wasm'

/** Instantiate the engine from its bytes, synchronously. A second call does nothing. */
export function initEpubEngineSync(bytes: BufferSource): void {
  initEngineSync(bytes)
}

/** Instantiate the engine from a URL, a response, its bytes or a compiled module. Await it before the first call. */
export function initEpubEngine(source: Parameters<typeof initEngine>[0]): Promise<void> {
  return initEngine(source)
}

/** Whether the engine has been started. */
export function epubEngineReady(): boolean {
  return engineReady()
}
