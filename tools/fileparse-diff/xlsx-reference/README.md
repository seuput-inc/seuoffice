# XLSX dependencies of the frozen readers

These files are the TypeScript dependencies used by the attachment comparisons,
copied from `packages/xlsx-gateway/src` at `5a908560a8925c42fc53a480b7292cf88b3e7f0d`.
Only the type imports of `workbook-dsl` and `edit-schemas` use package paths.
Keep these snapshots independent of the production WASM bindings.

The local tsconfig resolves gateway imports from the frozen readers here. Fault
probes and isolated readers also use this config when started at the repository root.
Run comparisons through the scripts in `tools/fileparse-diff`.
