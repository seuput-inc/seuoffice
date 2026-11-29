import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { dirname, isAbsolute, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const OVERRIDE_DIR = join(dirname(fileURLToPath(import.meta.url)), 'crate-license-overrides')
const LICENSE_PATH = { electron: 'dist/LICENSE' }
/**
 * A license or copyright file, with any suffix: LICENSE, LICENSE.md,
 * LICENSE-MIT, LICENSE-APACHE, LICENCE.txt, COPYING, COPYRIGHT, LICENSE-WHATWG.
 * Dual-licensed packages (most Rust crates) carry one file per license, and
 * every one of them is kept: the MIT file holds the copyright line the
 * Apache text lacks.
 */
export const LICENSE_FILE = /^(LICEN[CS]E|COPYING|COPYRIGHT)([-._].*)?$/i
/** source files that happen to share the name (license.js, LICENSE.rs) are not texts */
const NOT_TEXT = /\.(m?[jt]sx?|cjs|json|map|rs|py|go|sh)$/i

const OBJC2_TRIO = {
  spdx: 'Zlib OR Apache-2.0 OR MIT',
  file: 'objc2-trio.txt',
  source:
    'https://github.com/madsmtm/objc2/blob/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md',
}

const OBJC2_MIT = {
  spdx: 'MIT',
  file: 'objc2-mit.txt',
  source:
    'https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md',
}

/**
 * Exact crate@version -> verified verbatim upstream license overrides for
 * workspace subcrates whose published crates.io tarballs omit their repository
 * root LICENSE file. Every entry is pinned to a specific crate version, exact
 * Cargo.toml SPDX expression, and checked-in verbatim upstream license text
 * with verified copyright holders. Any unpinned crate, version bump, or SPDX
 * change fails closed.
 */
export const VERIFIED_CRATE_OVERRIDES = Object.freeze({
  'alloc-stdlib@0.3.0': {
    spdx: 'BSD-3-Clause',
    file: 'alloc-stdlib-0.3.0.txt',
    source:
      'https://github.com/dropbox/rust-alloc-no-stdlib/blob/0a81fd6928ea3b33c8cd484aa4575d50ffb98012/LICENSE',
  },
  'block2@0.6.2': OBJC2_MIT,
  'clipboard-win@5.4.3': {
    spdx: 'BSL-1.0',
    file: 'clipboard-win-5.4.3.txt',
    source:
      'https://github.com/DoumanAsh/clipboard-win/blob/ed27008ae5d1f10cfbb266de039f0fb35fd05a56/LICENSE',
  },
  'dispatch2@0.3.1': OBJC2_TRIO,
  'jsonschema-regex@0.61.2': {
    spdx: 'MIT',
    file: 'jsonschema-0.61.2.txt',
    source:
      'https://github.com/Stranger6667/jsonschema/blob/0e82636fde8b2afb5e712ede6c261166ea10fc17/LICENSE',
  },
  'jsonschema-value@0.61.2': {
    spdx: 'MIT',
    file: 'jsonschema-0.61.2.txt',
    source:
      'https://github.com/Stranger6667/jsonschema/blob/0e82636fde8b2afb5e712ede6c261166ea10fc17/LICENSE',
  },
  'objc2@0.6.5': OBJC2_MIT,
  'objc2-app-kit@0.3.2': OBJC2_TRIO,
  'objc2-av-foundation@0.3.2': OBJC2_TRIO,
  'objc2-cloud-kit@0.3.2': OBJC2_TRIO,
  'objc2-core-data@0.3.2': OBJC2_TRIO,
  'objc2-core-foundation@0.3.2': OBJC2_TRIO,
  'objc2-core-graphics@0.3.2': OBJC2_TRIO,
  'objc2-core-image@0.3.2': OBJC2_TRIO,
  'objc2-core-media@0.3.2': OBJC2_TRIO,
  'objc2-core-services@0.3.2': OBJC2_TRIO,
  'objc2-core-text@0.3.2': OBJC2_TRIO,
  'objc2-core-video@0.3.2': OBJC2_TRIO,
  'objc2-encode@4.1.0': OBJC2_MIT,
  'objc2-exception-helper@0.1.1': OBJC2_TRIO,
  'objc2-foundation@0.3.2': OBJC2_MIT,
  'objc2-quartz-core@0.3.2': OBJC2_TRIO,
  'objc2-web-kit@0.3.2': OBJC2_TRIO,
  'uuid-simd@0.8.0': {
    spdx: 'MIT',
    file: 'simd-0.8.0.txt',
    source: 'https://github.com/Nugine/simd/blob/d74c030d9dc4f3cae02146d1f497ff62726ef09a/LICENSE',
  },
  'vsimd@0.8.0': {
    spdx: 'MIT',
    file: 'simd-0.8.0.txt',
    source: 'https://github.com/Nugine/simd/blob/d74c030d9dc4f3cae02146d1f497ff62726ef09a/LICENSE',
  },
  'webview2-com@0.39.1': {
    spdx: 'MIT',
    file: 'webview2-rs-0.39.1.txt',
    source:
      'https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE',
  },
  'webview2-com-sys@0.39.1': {
    spdx: 'MIT',
    file: 'webview2-rs-0.39.1.txt',
    source:
      'https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE',
  },
  'wuff@0.2.10': {
    spdx: 'MIT',
    file: 'wuff-0.2.10.txt',
    source:
      'https://github.com/nicoburns/wuff/blob/0bb77cb3448100b8f560abf796014c8b85d75e23/LICENSE',
  },
  'yasna@0.5.2': {
    spdx: 'MIT OR Apache-2.0',
    file: 'yasna-0.5.2.txt',
    source:
      'https://github.com/qnighy/yasna.rs/blob/b7e65f9a4c317494cce2d18ea02b3d6eaaea7985/LICENSE-MIT',
  },
  'zune-core@0.4.12': {
    spdx: 'MIT OR Apache-2.0 OR Zlib',
    file: 'zune-image.txt',
    source:
      'https://github.com/etemesi254/zune-image/blob/f8fbb123d5ed04441e8324a555bfcda0cb1bd28f/LICENSE.md',
  },
  'zune-jpeg@0.4.21': {
    spdx: 'MIT OR Apache-2.0 OR Zlib',
    file: 'zune-image.txt',
    source:
      'https://github.com/etemesi254/zune-image/blob/fa2c767a01d7d9373911d0bf63e0588553d67e0e/LICENSE.md',
  },
})

const cachedOverrides = new Map()

function readOverrideFile(file) {
  if (!cachedOverrides.has(file)) {
    const fullPath = join(OVERRIDE_DIR, file)
    cachedOverrides.set(
      file,
      existsSync(fullPath) && statSync(fullPath).isFile()
        ? readFileSync(fullPath, 'utf8').trim() || null
        : null,
    )
  }
  return cachedOverrides.get(file)
}

/** the license file names in a directory, in a stable (code point) order */
export function licenseFiles(dir) {
  return readdirSync(dir, { withFileTypes: true })
    .filter((e) => e.isFile() && LICENSE_FILE.test(e.name) && !NOT_TEXT.test(e.name))
    .map((e) => e.name)
    .sort()
}

export function licenseText(name, dir) {
  const override = LICENSE_PATH[name]
  if (override && existsSync(join(dir, override))) {
    return readFileSync(join(dir, override), 'utf8').trim()
  }
  const texts = licenseFiles(dir)
    .map((file) => readFileSync(join(dir, file), 'utf8').trim())
    .filter(Boolean)
  const unique = [...new Set(texts)]
  return unique.length > 0 ? unique.join('\n\n') : null
}

/**
 * Resolves verified license and copyright text for a Cargo crate:
 * 1. Verbatim LICENSE/COPYING/COPYRIGHT files in the crate directory.
 * 2. Safe in-crate `license-file` path declared in Cargo.toml.
 * 3. Exact crate@version + SPDX-pinned verbatim upstream license override in
 *    `tools/crate-license-overrides/` for textless workspace subcrates.
 *
 * Always fails closed (returns null) when the unpacked crate directory is
 * missing or no verified license/copyright text exists for that exact version.
 */
export function resolveCrateLicenseText(crate) {
  if (!crate?.dir || !existsSync(crate.dir)) return null
  const verbatim = licenseText(crate.name, crate.dir)
  if (verbatim) return verbatim

  if (crate.licenseFile) {
    const candidate = resolve(crate.dir, crate.licenseFile)
    const rel = relative(crate.dir, candidate)
    if (
      rel &&
      !rel.startsWith('..') &&
      !isAbsolute(rel) &&
      existsSync(candidate) &&
      statSync(candidate).isFile()
    ) {
      const fromDeclared = readFileSync(candidate, 'utf8').trim()
      if (fromDeclared) return fromDeclared
    }
  }

  if (!crate.name || !crate.version) return null
  const key = `${crate.name}@${crate.version}`
  if (!Object.hasOwn(VERIFIED_CRATE_OVERRIDES, key)) return null
  const entry = VERIFIED_CRATE_OVERRIDES[key]
  const declaredSpdx = crate.license ?? crate.spdx ?? null
  if (declaredSpdx !== entry.spdx) return null
  return readOverrideFile(entry.file)
}
