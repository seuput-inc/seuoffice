import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { runInNewContext } from 'node:vm'
import { describe, expect, it, vi } from 'vitest'
import { NsisUpdater } from 'electron-updater/out/NsisUpdater'
import updateRepository from '../update-repository.json'

/**
 * What the update feed is configured to be, as opposed to how the updater
 * behaves on it (updater.test.ts): the installer is built unsigned and must
 * still be able to update itself from the GitHub release repository.
 */

const require = createRequire(import.meta.url)
const SHELL = join(dirname(fileURLToPath(import.meta.url)), '..')
const ROOT = join(SHELL, '../..')

/** The packaging config as a build host with this environment would load it
 * (same approach as product-identity.test.ts). */
function loadBuilderConfig(env: Record<string, string> = {}) {
  const configModule = { exports: {} as ReturnType<typeof require> }
  runInNewContext(readFileSync(join(SHELL, 'electron-builder.cjs'), 'utf8'), {
    module: configModule,
    __dirname: SHELL,
    process: { platform: 'win32', arch: 'x64', env: { ...env } },
    require: (id: string) =>
      id === 'node:fs' ? { ...require(id), existsSync: () => true } : require(id),
  })
  return configModule.exports
}

describe('unsigned Windows builds can update', () => {
  /**
   * electron-updater 6.8.9, NsisUpdater.verifySignature: the downloaded
   * installer's Authenticode signature is compared against `publisherName`
   * from the installed app's app-update.yml — and only when that key exists.
   * This runs the dependency's own method on the two shapes of that file.
   */
  const verifySignature = (appUpdateYml: Record<string, unknown>) => {
    const verify = vi.fn(() => Promise.resolve<string | null>('not signed by the publisher'))
    const outcome = (
      NsisUpdater.prototype as unknown as {
        verifySignature(this: unknown, file: string): Promise<string | null>
      }
    ).verifySignature.call(
      {
        configOnDisk: { value: Promise.resolve(appUpdateYml) },
        _verifyUpdateCodeSignature: verify,
      },
      'C:\\cache\\pending\\IeumOffice-Setup-0.2.0.exe',
    )
    return { outcome, verify }
  }

  it('skips the signature check when app-update.yml names no publisher', async () => {
    const { outcome, verify } = verifySignature({
      provider: 'github',
      ...updateRepository,
      updaterCacheDirName: 'seuoffice-updater',
    })
    // null is "nothing wrong": NsisUpdater goes on to install the download
    await expect(outcome).resolves.toBeNull()
    expect(verify).not.toHaveBeenCalled()
  })

  it('would enforce it as soon as a publisher is baked in', async () => {
    const { outcome, verify } = verifySignature({
      provider: 'github',
      ...updateRepository,
      publisherName: ['Some Publisher'],
    })
    await expect(outcome).resolves.toBe('not signed by the publisher')
    expect(verify).toHaveBeenCalledWith(['Some Publisher'], expect.any(String))
  })

  it('the packaging config bakes in no publisher and configures no signing', () => {
    const config = loadBuilderConfig()
    expect(config.publish).toEqual([{ provider: 'github', ...updateRepository, channel: 'latest' }])
    expect(config.win.signtoolOptions).toBeUndefined()
    expect(config.win.azureSignOptions).toBeUndefined()
    expect(config.win.verifyUpdateCodeSignature).not.toBe(true)
  })
})

describe('macOS builds carry no Apple Developer ID', () => {
  it('signs ad hoc, notarizes nothing and keeps hardened runtime off', () => {
    // ad hoc ('-'), not null: Apple Silicon refuses to run an unsigned binary,
    // and without the setting electron-builder would pick a keychain identity
    const config = loadBuilderConfig({
      APPLE_ID: 'someone@example.test',
      CSC_NAME: 'Developer ID Application: Someone',
    })
    expect(config.mac.identity).toBe('-')
    expect(config.mac.notarize).toBe(false)
    // signed ad hoc, library validation would reject the Electron frameworks
    expect(config.mac.hardenedRuntime).toBe(false)
    expect(config.dmg.sign).toBe(false)
  })

  it('still ships the zip and its feed beside the dmg, arm64 only', () => {
    // the zip is what electron-builder writes latest-mac.yml from; the updater
    // reads that file to tell a Mac install a new version is out
    const config = loadBuilderConfig()
    expect(config.mac.target).toEqual([
      { target: 'dmg', arch: ['arm64'] },
      { target: 'zip', arch: ['arm64'] },
    ])
  })

  it('adds the Intel package when the build asks for it, each dmg named by CPU', () => {
    // decision 0065: SEUOFFICE_MAC_X64=1 adds the Intel package to a Mac build
    const config = loadBuilderConfig({ SEUOFFICE_MAC_X64: '1' })
    expect(config.mac.target).toEqual([
      { target: 'dmg', arch: ['arm64', 'x64'] },
      { target: 'zip', arch: ['arm64', 'x64'] },
    ])
    // the arm64 dmg keeps its old name; the x64 one is not left without a label
    expect(config.dmg.artifactName).toBe('${productName}-${version}-${arch}.${ext}')
    expect(config.mac.identity).toBe('-')
  })
})

describe('no trace of the upstream update service', () => {
  const sources = [
    'apps/shell/src/main/updater.ts',
    'apps/shell/src/main/update-window.ts',
    'apps/shell/src/main/update-resume.ts',
    'apps/shell/src/shared/update-api.ts',
    'apps/shell/src/preload/update.ts',
    'apps/shell/src/renderer/src/update.ts',
    'apps/shell/src/renderer/update.html',
  ]

  it.each(sources)('%s names no vendor update service', (file) => {
    const text = readFileSync(join(ROOT, file), 'utf8')
    expect(text).not.toMatch(/azure/i)
    expect(text).not.toContain('SEUOFFICE_UPDATE_URL')
  })
})

describe('release workflow and notice alignment (decision 0042)', () => {
  const desktopWorkflow = readFileSync(
    join(ROOT, '.github/workflows/seuoffice-desktop.yml'),
    'utf8',
  )
  const rustBundleWorkflow = readFileSync(
    join(ROOT, '.github/workflows/seuoffice-rust-bundle.yml'),
    'utf8',
  )

  it('publishes Tauri releases from G6-verified candidate bytes without rebuilding alongside web packages', () => {
    // workflow_dispatch exposes shell: [electron, tauri] plus candidate_run and g6_run without breaking Electron defaults
    expect(desktopWorkflow).toMatch(/^\s+shell:\s*$/m)
    expect(desktopWorkflow).toMatch(/options:\s*\[electron,\s*tauri\]/)
    expect(desktopWorkflow).toMatch(/default:\s*electron/)
    expect(desktopWorkflow).toMatch(/^\s+candidate_run:\s*$/m)
    expect(desktopWorkflow).toMatch(/^\s+g6_run:\s*$/m)

    // rust_bundle runs only for non-publishing builds and never rebuilds on a Tauri release
    const rustBundleSection = desktopWorkflow.slice(
      desktopWorkflow.indexOf('  rust_bundle:'),
      desktopWorkflow.indexOf('  windows:'),
    )
    expect(rustBundleSection).toContain("needs.version.outputs.publish != 'true'")
    expect(rustBundleSection).toContain("needs.version.outputs.shell == 'tauri'")
    expect(rustBundleSection).toContain('uses: ./.github/workflows/seuoffice-rust-bundle.yml')

    // release job requires rust_bundle skipped for shell=tauri and verifies/fetches G6-tested candidate bytes
    const releaseSection = desktopWorkflow.slice(desktopWorkflow.indexOf('  release:'))
    expect(releaseSection).toMatch(/needs:\s*\[version,\s*windows,\s*mac,\s*rust_bundle,\s*web\]/)
    expect(releaseSection).toContain("needs.version.outputs.shell == 'tauri'")
    expect(releaseSection).toContain("needs.rust_bundle.result == 'skipped'")
    expect(releaseSection).toContain('node scripts/verify-tauri-g6-candidate.mjs')
    expect(releaseSection).not.toContain('gh run download "$GITHUB_RUN_ID" --name rust-bundle-')
    expect(releaseSection).toContain('--name seuoffice-windows-x64')
    expect(releaseSection).toContain('--name seuoffice-mac-arm64')
    expect(releaseSection).toContain('--name seuoffice-web-packages')
    expect(releaseSection).toContain('-qa-loopback')

    // artifact names stay aligned with seuoffice-rust-bundle.yml
    expect(rustBundleWorkflow).toContain("'rust-bundle' }}-${{ matrix.platform }}")
  })

  it('points SheetJS cfb Apache-2.0 notice in NOTICE to LICENSE-APACHE', () => {
    const notice = readFileSync(join(ROOT, 'NOTICE'), 'utf8')
    const cfbStart = notice.indexOf('SheetJS cfb')
    expect(cfbStart).toBeGreaterThan(-1)
    const cfbSection = notice.slice(cfbStart, notice.indexOf('MCP TypeScript SDK', cfbStart))
    expect(cfbSection).toContain('LICENSE-APACHE')
    expect(cfbSection).not.toContain('(the license of this\nrepository, in LICENSE)')
  })
})
