import assert from 'node:assert/strict'
import childProcess from 'node:child_process'
import { syncBuiltinESMExports } from 'node:module'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { OFFICE_WASM_MANIFEST, officeWasmCrates } from './office-wasm-crates.mjs'

function converter(name, overrides = {}) {
  return {
    id: name,
    name,
    version: '0.1.0',
    manifest_path: join(dirname(OFFICE_WASM_MANIFEST), name, 'Cargo.toml'),
    source: null,
    license: 'FSL-1.1-ALv2',
    ...overrides,
  }
}

// Supply the resolved Cargo graph without downloading dependencies or building WASM.
function notices(t, packages, members = packages.map((p) => p.id)) {
  t.mock.method(childProcess, 'execFileSync', (_, [command]) =>
    command === 'tree'
      ? packages.map((p) => `${p.name} v${p.version}`).join('\n')
      : JSON.stringify({ packages, workspace_members: members }),
  )
  syncBuiltinESMExports()
  try {
    return officeWasmCrates().map((crate) => crate.name)
  } finally {
    t.mock.restoreAll()
    syncBuiltinESMExports()
  }
}

test('project converters keep notices for ports without requiring separate license files', (t) => {
  const port = { name: 'ported-library', version: '1.0.0', license: 'MIT' }
  const doc = converter('doc-converter', { metadata: { notices: { ported: [port] } } })
  assert.deepEqual(notices(t, [doc, converter('pdf-converter')]), ['ported-library'])
})

test('the converter exception does not hide other dependencies or licenses', (t) => {
  const doc = converter('doc-converter')
  for (const pkg of [
    converter('pdf-analyzer'),
    { ...doc, source: 'registry+https://example.org' },
    {
      ...doc,
      manifest_path: join(dirname(OFFICE_WASM_MANIFEST), 'vendor', 'doc-converter', 'Cargo.toml'),
    },
    { ...doc, license: 'MIT' },
    { ...doc, license_file: 'COPYING' },
  ]) {
    assert.deepEqual(notices(t, [pkg]), [pkg.name])
  }
  assert.deepEqual(notices(t, [doc], []), [doc.name])
})
