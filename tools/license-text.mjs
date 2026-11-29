import { createHash } from 'node:crypto'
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

const SPDX_MIT_SECTION = Object.freeze({
  kind: 'spdx-referenced',
  spdx: 'MIT',
  file: 'spdx-MIT.txt',
  source: 'https://opensource.org/license/mit',
  sha256: '508a77d2e7b51d98adeed32648ad124b7b30241a8e70b2e72c99f92d8e5874d1',
})

const SPDX_ZLIB_SECTION = Object.freeze({
  kind: 'spdx-referenced',
  spdx: 'Zlib',
  file: 'spdx-Zlib.txt',
  source: 'https://zlib.net/zlib_license.html',
  sha256: 'a21dce428401139053a8afe0d48ddc51f0d2d943d46866e58624a7512f44d22c',
})

const OBJC2_ATTRIBUTION =
  'Copyright (c) Mads Marquart and the objc2 contributors (https://github.com/madsmtm/objc2)'
const OBJC2_ATTRIBUTION_SOURCE =
  'https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/Cargo.toml'

const OBJC2_LICENSE_MD_0_6 = Object.freeze({
  kind: 'upstream-verbatim',
  file: 'objc2-LICENSE.md.txt',
  source:
    'https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md',
  sha256: '7f976f7e9cb2d87df7230606feb932c3f21ac0e664045a775b600046ff850c54',
})

const OBJC2_LICENSE_MD_0_3 = Object.freeze({
  kind: 'upstream-verbatim',
  file: 'objc2-LICENSE.md.txt',
  source:
    'https://github.com/madsmtm/objc2/blob/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md',
  sha256: '7f976f7e9cb2d87df7230606feb932c3f21ac0e664045a775b600046ff850c54',
})

const OBJC2_TRIO = Object.freeze({
  spdx: 'Zlib OR Apache-2.0 OR MIT',
  attribution: OBJC2_ATTRIBUTION,
  attributionSource: OBJC2_ATTRIBUTION_SOURCE,
  sections: Object.freeze([OBJC2_LICENSE_MD_0_3, SPDX_ZLIB_SECTION, SPDX_MIT_SECTION]),
})

const OBJC2_MIT = Object.freeze({
  spdx: 'MIT',
  attribution: OBJC2_ATTRIBUTION,
  attributionSource: OBJC2_ATTRIBUTION_SOURCE,
  sections: Object.freeze([OBJC2_LICENSE_MD_0_6, SPDX_MIT_SECTION]),
})

const singleVerbatim = (spdx, file, source, sha256) =>
  Object.freeze({
    spdx,
    sections: Object.freeze([Object.freeze({ kind: 'upstream-verbatim', file, source, sha256 })]),
  })

/**
 * Exact crate@version -> verified verbatim upstream license overrides for
 * workspace subcrates whose published crates.io tarballs omit their repository
 * root LICENSE file. Every section is pinned by kind (`upstream-verbatim` or
 * `spdx-referenced`), source URL, and SHA-256 digest checked at runtime. Any
 * unpinned crate, version bump, SPDX mismatch, or section hash drift fails closed.
 */
export const VERIFIED_CRATE_OVERRIDES = Object.freeze({
  'alloc-stdlib@0.3.0': singleVerbatim(
    'BSD-3-Clause',
    'alloc-stdlib-0.3.0.txt',
    'https://github.com/dropbox/rust-alloc-no-stdlib/blob/0a81fd6928ea3b33c8cd484aa4575d50ffb98012/LICENSE',
    'c0c56f26d9c051cac4d200c34c84e7ae9aaa853e01a982a1df08b09931e518ae',
  ),
  'block2@0.6.2': OBJC2_MIT,
  'clipboard-win@5.4.3': singleVerbatim(
    'BSL-1.0',
    'clipboard-win-5.4.3.txt',
    'https://github.com/DoumanAsh/clipboard-win/blob/ed27008ae5d1f10cfbb266de039f0fb35fd05a56/LICENSE',
    'c9bff75738922193e67fa726fa225535870d2aa1059f91452c411736284ad566',
  ),
  'dispatch2@0.3.1': OBJC2_TRIO,
  'jsonschema-regex@0.61.2': singleVerbatim(
    'MIT',
    'jsonschema-0.61.2.txt',
    'https://github.com/Stranger6667/jsonschema/blob/0e82636fde8b2afb5e712ede6c261166ea10fc17/LICENSE',
    '117829c3ca21efb132d81a44b55363d395ab8eea18526873bc828da4c0e5f038',
  ),
  'jsonschema-value@0.61.2': singleVerbatim(
    'MIT',
    'jsonschema-0.61.2.txt',
    'https://github.com/Stranger6667/jsonschema/blob/0e82636fde8b2afb5e712ede6c261166ea10fc17/LICENSE',
    '117829c3ca21efb132d81a44b55363d395ab8eea18526873bc828da4c0e5f038',
  ),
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
  'uuid-simd@0.8.0': singleVerbatim(
    'MIT',
    'simd-0.8.0.txt',
    'https://github.com/Nugine/simd/blob/d74c030d9dc4f3cae02146d1f497ff62726ef09a/LICENSE',
    '14e66de892a0e218a4d60b2cc41a17a28080c46621d812fa2471983d8c524748',
  ),
  'vsimd@0.8.0': singleVerbatim(
    'MIT',
    'simd-0.8.0.txt',
    'https://github.com/Nugine/simd/blob/d74c030d9dc4f3cae02146d1f497ff62726ef09a/LICENSE',
    '14e66de892a0e218a4d60b2cc41a17a28080c46621d812fa2471983d8c524748',
  ),
  'webview2-com@0.39.1': singleVerbatim(
    'MIT',
    'webview2-rs-0.39.1.txt',
    'https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE',
    '0dcf41516e608bbcb6cdc5229feb7b86fe4a643b85e7df251133c93408fdac73',
  ),
  'webview2-com-sys@0.39.1': singleVerbatim(
    'MIT',
    'webview2-rs-0.39.1.txt',
    'https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE',
    '0dcf41516e608bbcb6cdc5229feb7b86fe4a643b85e7df251133c93408fdac73',
  ),
  'wuff@0.2.10': singleVerbatim(
    'MIT',
    'wuff-0.2.10.txt',
    'https://github.com/nicoburns/wuff/blob/0bb77cb3448100b8f560abf796014c8b85d75e23/LICENSE',
    '68e919f7683983aeaef30f09f955f4769a7f540aa71d1b089a1abd7b451a3f21',
  ),
  'yasna@0.5.2': Object.freeze({
    spdx: 'MIT OR Apache-2.0',
    sections: Object.freeze([
      Object.freeze({
        kind: 'upstream-verbatim',
        file: 'yasna-0.5.2-LICENSE-MIT.txt',
        source:
          'https://github.com/qnighy/yasna.rs/blob/b7e65f9a4c317494cce2d18ea02b3d6eaaea7985/LICENSE-MIT',
        sha256: '2a7df90e60fd5512b8bca35d3ce90e068f21c52d962855053fd1d9e2e7ca0f16',
      }),
      Object.freeze({
        kind: 'upstream-verbatim',
        file: 'yasna-0.5.2-LICENSE-APACHE.txt',
        source:
          'https://github.com/qnighy/yasna.rs/blob/b7e65f9a4c317494cce2d18ea02b3d6eaaea7985/LICENSE-APACHE',
        sha256: '143368af9701a24ebaf89fe5310ad8116ca71e8e99f17415c0dd893f6a256ae4',
      }),
    ]),
  }),
  'zune-core@0.4.12': Object.freeze({
    spdx: 'MIT OR Apache-2.0 OR Zlib',
    sections: Object.freeze([
      Object.freeze({
        kind: 'upstream-verbatim',
        file: 'zune-image-LICENSE.md.txt',
        source:
          'https://github.com/etemesi254/zune-image/blob/f8fbb123d5ed04441e8324a555bfcda0cb1bd28f/LICENSE.md',
        sha256: '07dd1c7661a3393fd6f808aae97e76c2ed780b9bdf41f84c3fb07663f96af709',
      }),
      Object.freeze({
        kind: 'upstream-verbatim',
        file: 'zune-image-LICENSE-ZLIB.txt',
        source:
          'https://github.com/etemesi254/zune-image/blob/f8fbb123d5ed04441e8324a555bfcda0cb1bd28f/LICENSE-ZLIB',
        sha256: '7fa429541e55b1509909e058f2d21a37467e4958ec713b357f6e0cf9dc4ee352',
      }),
      SPDX_MIT_SECTION,
    ]),
  }),
  'zune-jpeg@0.4.21': Object.freeze({
    spdx: 'MIT OR Apache-2.0 OR Zlib',
    sections: Object.freeze([
      Object.freeze({
        kind: 'upstream-verbatim',
        file: 'zune-image-LICENSE.md.txt',
        source:
          'https://github.com/etemesi254/zune-image/blob/fa2c767a01d7d9373911d0bf63e0588553d67e0e/LICENSE.md',
        sha256: '07dd1c7661a3393fd6f808aae97e76c2ed780b9bdf41f84c3fb07663f96af709',
      }),
      Object.freeze({
        kind: 'upstream-verbatim',
        file: 'zune-image-LICENSE-ZLIB.txt',
        source:
          'https://github.com/etemesi254/zune-image/blob/fa2c767a01d7d9373911d0bf63e0588553d67e0e/LICENSE-ZLIB',
        sha256: '7fa429541e55b1509909e058f2d21a37467e4958ec713b357f6e0cf9dc4ee352',
      }),
      SPDX_MIT_SECTION,
    ]),
  }),
})

const cachedVerifiedFiles = new Map()

/**
 * Reads a checked-in override section file and verifies its exact SHA-256 digest.
 * Returns null (fail-closed) if the file is missing, empty, or does not match `section.sha256`.
 */
export function verifyOverrideSectionHash(section) {
  if (!section?.file || !/^[a-f0-9]{64}$/.test(section.sha256 ?? '')) return null
  const cacheKey = `${section.file}:${section.sha256}`
  if (cachedVerifiedFiles.has(cacheKey)) return cachedVerifiedFiles.get(cacheKey)
  const fullPath = join(OVERRIDE_DIR, section.file)
  if (!existsSync(fullPath) || !statSync(fullPath).isFile()) {
    cachedVerifiedFiles.set(cacheKey, null)
    return null
  }
  const bytes = readFileSync(fullPath)
  const actual = createHash('sha256').update(bytes).digest('hex')
  if (actual !== section.sha256) {
    cachedVerifiedFiles.set(cacheKey, null)
    return null
  }
  const text = bytes.toString('utf8').trim() || null
  cachedVerifiedFiles.set(cacheKey, text)
  return text
}

function readVerifiedOverride(entry) {
  if (!Array.isArray(entry.sections) || entry.sections.length === 0) return null
  const parts = []
  if (entry.attribution) parts.push(entry.attribution)
  for (const section of entry.sections) {
    const text = verifyOverrideSectionHash(section)
    if (!text) return null
    parts.push(text)
  }
  return parts.join('\n\n')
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
 * 3. Exact crate@version + SPDX-pinned, SHA-256-verified override sections in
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
  return readVerifiedOverride(entry)
}
