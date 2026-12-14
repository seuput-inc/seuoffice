// Starts the Rust engine behind @seuoffice/epub-engine in this page. Imported first by the
// page entry (main.tsx): a module with top-level await holds back the modules imported
// after it, so nothing evaluates before the engine runs.
import { initEpubEngine } from '@seuoffice/epub-engine/init'
import engineUrl from '@seuoffice/epub-engine/engine-url'

await initEpubEngine(engineUrl)
