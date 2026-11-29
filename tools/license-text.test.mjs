import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import * as licenseMod from './license-text.mjs'

function withTempDir(fn) {
  const dir = mkdtempSync(join(tmpdir(), 'seuoffice-license-text-'))
  try {
    return fn(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

test('resolveCrateLicenseText reproduces alloc-stdlib BSD-3-Clause when tarball omits LICENSE', () => {
  assert.equal(typeof licenseMod.resolveCrateLicenseText, 'function')
  withTempDir((dir) => {
    const text = licenseMod.resolveCrateLicenseText({
      name: 'alloc-stdlib',
      version: '0.3.0',
      license: 'BSD-3-Clause',
      spdx: 'BSD-3-Clause',
      authors: ['Daniel Reiter Horn <danielrh@dropbox.com>'],
      dir,
    })
    assert.ok(text, 'expected BSD-3-Clause fallback text for textless crate')
    assert.match(text, /Daniel Reiter Horn <danielrh@dropbox\.com>/)
    assert.match(text, /Redistribution and use in source and binary forms/)
    assert.match(text, /Neither the name of the copyright holder/)
  })
})

test('resolveCrateLicenseText resolves objc2 workspace crates and deduplicates identical texts', () => {
  assert.equal(typeof licenseMod.resolveCrateLicenseText, 'function')
  withTempDir((dir) => {
    const a = licenseMod.resolveCrateLicenseText({
      name: 'objc2-core-foundation',
      version: '0.3.2',
      license: 'Zlib OR Apache-2.0 OR MIT',
      spdx: 'Zlib OR Apache-2.0 OR MIT',
      authors: [],
      dir,
    })
    const b = licenseMod.resolveCrateLicenseText({
      name: 'objc2-app-kit',
      version: '0.3.2',
      license: 'Zlib OR Apache-2.0 OR MIT',
      spdx: 'Zlib OR Apache-2.0 OR MIT',
      authors: [],
      dir,
    })
    assert.ok(a, 'expected permissive SPDX fallback text')
    assert.equal(a, b, 'authorless workspace crates with identical SPDX should deduplicate')
  })
})

test('resolveCrateLicenseText prefers verbatim license files and safe Cargo license_file paths', () => {
  assert.equal(typeof licenseMod.resolveCrateLicenseText, 'function')
  withTempDir((dir) => {
    writeFileSync(join(dir, 'LICENSE-MIT'), 'Custom verbatim MIT notice\n')
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'custom-crate',
        license: 'MIT',
        dir,
      }),
      'Custom verbatim MIT notice',
    )
  })

  withTempDir((dir) => {
    mkdirSync(join(dir, 'docs'))
    writeFileSync(join(dir, 'docs', 'LICENSE.txt'), 'Nested custom license text\n')
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'nested-crate',
        license: null,
        licenseFile: 'docs/LICENSE.txt',
        dir,
      }),
      'Nested custom license text',
    )
  })

  withTempDir((dir) => {
    // Escaping path traversal must not read outside crate dir.
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'escape-crate',
        license: null,
        licenseFile: '../../LICENSE',
        dir,
      }),
      null,
    )
  })
})

test('resolveCrateLicenseText handles compound SPDX expressions and fails closed on non-permissive or missing dirs', () => {
  assert.equal(typeof licenseMod.resolveCrateLicenseText, 'function')
  withTempDir((dir) => {
    const andUnicode = licenseMod.resolveCrateLicenseText({
      name: 'unicode-ident',
      license: '(MIT OR Apache-2.0) AND Unicode-3.0',
      dir,
    })
    assert.ok(andUnicode)
    assert.match(andUnicode, /UNICODE LICENSE V3/i)

    const triLicensed = licenseMod.resolveCrateLicenseText({
      name: 'r-efi',
      license: 'MIT OR Apache-2.0 OR LGPL-2.1-or-later',
      spdx: 'MIT (tri-licensed MIT/Apache-2.0/LGPL-2.1-or-later, used under MIT)',
      dir,
    })
    assert.ok(triLicensed)
    assert.match(triLicensed, /Permission is hereby granted, free of charge/)

    const llvm = licenseMod.resolveCrateLicenseText({
      name: 'wasi-like',
      license: 'Apache-2.0 WITH LLVM-exception',
      dir,
    })
    assert.ok(llvm)
    assert.match(llvm, /Apache License/i)
    assert.match(llvm, /LLVM Exceptions to the Apache 2\.0 License/i)

    // Non-permissive, missing, or partially non-permissive AND expressions must fail closed.
    assert.equal(
      licenseMod.resolveCrateLicenseText({ name: 'gpl-crate', license: 'GPL-3.0-only', dir }),
      null,
    )
    assert.equal(
      licenseMod.resolveCrateLicenseText({ name: 'mpl-crate', license: 'MPL-2.0', dir }),
      null,
    )
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'mixed-and',
        license: 'MIT AND GPL-3.0-only',
        dir,
      }),
      null,
    )
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'unknown-crate',
        license: null,
        spdx: 'see repository',
        dir,
      }),
      null,
    )
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'missing-dir',
        license: 'MIT',
        dir: join(dir, 'does-not-exist'),
      }),
      null,
    )
    assert.equal(
      licenseMod.resolveCrateLicenseText({ name: 'null-dir', license: 'MIT', dir: null }),
      null,
    )
  })
})
