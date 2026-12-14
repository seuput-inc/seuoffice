# The frozen TypeScript EPUB engine

packages/epub-engine/src as it was at b6a602ab5c990435bde6d9b5724512cf083b8faa, the last commit before
the package became a binding of the Rust engine (crates/epub-engine) over the shared wasm build
(decision 0046). The gate (tools/epub-diff), its fault planting and the EPUB reference of
tools/fileparse-diff compare the Rust engine with this copy. No app or package imports it.

Do not edit these files. The one change made in moving them is the relative path of the
`/// <reference path>` in translate/index.ts.
