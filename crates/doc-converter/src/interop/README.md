# Conversion parity

The native shell and office-wasm use the same PPT and ODP converters.
`reference-output.json` is the original TypeScript oracle. Its provenance
records the input hashes and the PPTX reference engine revision. To reproduce
it, use the generator and sources together at revision `f10f8f43c` on Node
26.5.0. The generator is
`crates/main-core/src/slides/legacy_presentation/reference.mts` in that
revision. Running the generator against the WASM adapters would compare
the engine to itself.

The native tests check the fixture's case metadata, package parts, XML
semantics and unit conversions. The presentation parity test in
`packages/odf2ooxml` also exercises the JavaScript adapters and WASM frame.
For ODT, the text importer test compares the block count, drop counts and
SHA-256 of every uncompressed DOCX member with the original importer's
output at a fixed clock time.
