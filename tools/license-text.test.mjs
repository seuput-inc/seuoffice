import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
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

test('resolveCrateLicenseText uses pinned verbatim upstream copyright/license for verified textless crates', () => {
  withTempDir((dir) => {
    const alloc = licenseMod.resolveCrateLicenseText({
      name: 'alloc-stdlib',
      version: '0.3.0',
      license: 'BSD-3-Clause',
      spdx: 'BSD-3-Clause',
      dir,
    })
    assert.ok(alloc)
    assert.match(alloc, /Copyright \(c\) 2016 Dropbox, Inc\./)
    assert.match(alloc, /Redistribution and use in source and binary forms/)

    const webview = licenseMod.resolveCrateLicenseText({
      name: 'webview2-com',
      version: '0.39.1',
      license: 'MIT',
      spdx: 'MIT',
      dir,
    })
    assert.ok(webview)
    assert.match(webview, /Copyright \(c\) 2021 Bill Avery/)

    const wuff = licenseMod.resolveCrateLicenseText({
      name: 'wuff',
      version: '0.2.10',
      license: 'MIT',
      spdx: 'MIT',
      dir,
    })
    assert.ok(wuff)
    assert.match(wuff, /Copyright \(c\) 2013-2017 by the WOFF2 Authors/)
    assert.match(wuff, /Copyright \(c\) 2025 by Nico Burns/)

    const objcA = licenseMod.resolveCrateLicenseText({
      name: 'objc2-core-foundation',
      version: '0.3.2',
      license: 'Zlib OR Apache-2.0 OR MIT',
      spdx: 'Zlib OR Apache-2.0 OR MIT',
      dir,
    })
    const objcB = licenseMod.resolveCrateLicenseText({
      name: 'objc2-app-kit',
      version: '0.3.2',
      license: 'Zlib OR Apache-2.0 OR MIT',
      spdx: 'Zlib OR Apache-2.0 OR MIT',
      dir,
    })
    assert.ok(objcA)
    assert.equal(objcA, objcB, 'same upstream objc2 license text should deduplicate')
    assert.match(objcA, /Mads Marquart/)
    assert.match(objcA, /zlib License|This software is provided 'as-is'/)

    // Every pinned override entry must declare explicit section provenance + SHA-256 and pass verification.
    for (const [key, entry] of Object.entries(licenseMod.VERIFIED_CRATE_OVERRIDES)) {
      const [name, version] = key.split('@')
      assert.ok(
        Array.isArray(entry.sections) && entry.sections.length > 0,
        `${key} must declare explicit sections metadata`,
      )
      for (const section of entry.sections) {
        assert.ok(
          ['upstream-verbatim', 'spdx-referenced'].includes(section.kind),
          `${key} section kind must be upstream-verbatim or spdx-referenced`,
        )
        assert.match(
          section.source ?? '',
          /^https:\/\//,
          `${key} section must have https source URL`,
        )
        assert.match(section.sha256 ?? '', /^[a-f0-9]{64}$/, `${key} section must pin SHA-256`)
      }
      const resolved = licenseMod.resolveCrateLicenseText({
        name,
        version,
        license: entry.spdx,
        spdx: entry.spdx,
        dir,
      })
      assert.ok(resolved && resolved.length >= 200, `${key} override must resolve to full text`)
      assert.doesNotMatch(resolved, /Full legal code:/i, `${key} must not use abbreviated summary`)
    }
    assert.equal(typeof licenseMod.verifyOverrideSectionHash, 'function')
    assert.equal(
      licenseMod.verifyOverrideSectionHash({
        kind: 'upstream-verbatim',
        file: 'alloc-stdlib-0.3.0.txt',
        source: 'https://example.invalid',
        sha256: '0'.repeat(64),
      }),
      null,
      'mismatched section SHA-256 must fail closed',
    )
  })
})

test('resolveCrateLicenseText fails closed for unverified crates, version bumps, or SPDX mismatches', () => {
  assert.equal(
    'spdxLicenseText' in licenseMod,
    false,
    'generic SPDX template generator must not exist as a release fallback',
  )
  withTempDir((dir) => {
    // Unverified crate with a permissive SPDX must fail closed (no generic template fallback).
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'unverified-mit-crate',
        version: '1.2.3',
        license: 'MIT',
        spdx: 'MIT',
        dir,
      }),
      null,
    )
    // Unverified version of a pinned crate must fail closed.
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'alloc-stdlib',
        version: '0.4.0',
        license: 'BSD-3-Clause',
        spdx: 'BSD-3-Clause',
        dir,
      }),
      null,
    )
    // SPDX mismatch on a pinned crate@version must fail closed.
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'alloc-stdlib',
        version: '0.3.0',
        license: 'MIT',
        spdx: 'MIT',
        dir,
      }),
      null,
    )
    // Missing directory must fail closed even for pinned crates.
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'alloc-stdlib',
        version: '0.3.0',
        license: 'BSD-3-Clause',
        spdx: 'BSD-3-Clause',
        dir: join(dir, 'missing'),
      }),
      null,
    )
  })
})

test('resolveCrateLicenseText prefers verbatim license files and safe Cargo license_file paths', () => {
  withTempDir((dir) => {
    writeFileSync(join(dir, 'LICENSE-MIT'), 'Custom verbatim MIT notice\n')
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'any-crate',
        version: '0.1.0',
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
        version: '0.1.0',
        license: null,
        licenseFile: 'docs/LICENSE.txt',
        dir,
      }),
      'Nested custom license text',
    )
  })

  withTempDir((dir) => {
    assert.equal(
      licenseMod.resolveCrateLicenseText({
        name: 'escape-crate',
        version: '0.1.0',
        license: null,
        licenseFile: '../../LICENSE',
        dir,
      }),
      null,
    )
  })
})

test('pinned upstream-verbatim override files match exact upstream bytes without whitespace edits', () => {
  const overrideDir = join(import.meta.dirname, 'crate-license-overrides')
  const expectedUpstream = [
    {
      file: 'simd-0.8.0.txt',
      length: 1062,
      sha256: '71674605ec4c087fe9eb534e3e4f9e26eb2e4aabcd76a29fd156c6a844d44b3d',
      endsWithNewline: false,
    },
    {
      file: 'wuff-0.2.10.txt',
      length: 1104,
      sha256: '4b373ba4395e35d44ba1f41202c179b57ca3c5ba5e4a1aaafa1547aede7e1eb7',
      endsWithNewline: false,
    },
    {
      file: 'yasna-0.5.2-LICENSE-APACHE.txt',
      length: 10847,
      sha256: 'a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2',
      startsWith: ' '.repeat(30) + 'Apache License\n',
    },
    {
      file: 'zune-image-LICENSE.md.txt',
      length: 357,
      sha256: 'c6dff146a9f31848ac296faa5a08a4253caf2c384c86f906dc99e7fc0a39cc8c',
      endsWithNewline: false,
    },
  ]
  for (const spec of expectedUpstream) {
    const bytes = readFileSync(join(overrideDir, spec.file))
    assert.equal(bytes.length, spec.length, `${spec.file} byte length must match upstream verbatim`)
    assert.equal(
      createHash('sha256').update(bytes).digest('hex'),
      spec.sha256,
      `${spec.file} SHA-256 must match exact upstream commit bytes`,
    )
    const text = bytes.toString('utf8')
    if (spec.endsWithNewline === false) {
      assert.equal(text.endsWith('\n'), false, `${spec.file} must not add a trailing newline`)
    }
    if (spec.startsWith) {
      assert.ok(text.startsWith(spec.startsWith), `${spec.file} must preserve upstream indentation`)
    }
  }
})
