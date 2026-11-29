import { createHash } from 'node:crypto'
import {
  cpSync,
  existsSync,
  mkdtempSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
import { verifyTauriG6Candidate } from './verify-tauri-g6-candidate.mjs'

const ROOT = join(import.meta.dirname, '..')
const REPO = 'seuput-inc/seuoffice'
const SOURCE_SHA = '1111111111111111111111111111111111111111'
const CANDIDATE_DEF_SHA = '2222222222222222222222222222222222222222'
const G6_DEF_SHA = '3333333333333333333333333333333333333333'
const NEXT_DEF_SHA = '4444444444444444444444444444444444444444'
const VERSION = '0.13.0'
const NEXT_VERSION = '0.13.1'
const CANDIDATE_RUN = '90001'
const G6_RUN = '90002'
const NEXT_RUN = '90003'

const tempDirs: string[] = []

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix))
  tempDirs.push(dir)
  return dir
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!
    rmSync(dir, { recursive: true, force: true })
  }
})

function sha256(buf: Buffer): string {
  return createHash('sha256').update(buf).digest('hex')
}

function sha512Base64(buf: Buffer): string {
  return createHash('sha512').update(buf).digest('base64')
}

interface ChannelEntry {
  channel: 'latest' | 'stable'
  signing: 'unsigned' | 'ad-hoc'
  files: Array<{
    name: string
    relativePath: string
    sha256: string
    bytes: number
    kind: 'installer' | 'archive' | 'blockmap' | 'feed'
  }>
}

function buildFeedYaml(
  version: string,
  entries: Array<{ url: string; content: Buffer; blockMapSize: number }>,
): string {
  const lines = [`version: ${version}`, 'files:']
  for (const entry of entries) {
    lines.push(
      `  - url: ${entry.url}`,
      `    sha512: ${sha512Base64(entry.content)}`,
      `    size: ${entry.content.length}`,
      `    blockMapSize: ${entry.blockMapSize}`,
    )
  }
  lines.push(
    `path: ${entries[0].url}`,
    `sha512: ${sha512Base64(entries[0].content)}`,
    "releaseDate: '2026-11-30T00:00:00.000Z'",
  )
  return `${lines.join('\n')}\n`
}

function writePlatformVersionFiles(
  artifactDir: string,
  platform: 'win32' | 'darwin',
  version: string,
): { channels: ChannelEntry[]; bytesByName: Map<string, Buffer> } {
  const versionDir = join(artifactDir, version)
  mkdirSync(versionDir, { recursive: true })
  const signing = platform === 'win32' ? 'unsigned' : 'ad-hoc'
  const bytesByName = new Map<string, Buffer>()
  const channels: ChannelEntry[] = []

  for (const channel of ['latest', 'stable'] as const) {
    const suffix = channel === 'stable' ? '-stable' : ''
    const fileEntries: ChannelEntry['files'] = []

    if (platform === 'win32') {
      const exeName = `SeuOffice-Setup-${version}${suffix}.exe`
      const blockmapName = `${exeName}.blockmap`
      const feedName = `${channel}.yml`
      const exeBuf = Buffer.from(`fake-win-exe-${version}-${channel}-bytes`)
      const blockmapBuf = Buffer.from(`fake-win-blockmap-${version}-${channel}`)
      const feedBuf = Buffer.from(
        buildFeedYaml(version, [
          { url: exeName, content: exeBuf, blockMapSize: blockmapBuf.length },
        ]),
      )

      for (const [name, kind, buf] of [
        [exeName, 'installer', exeBuf],
        [blockmapName, 'blockmap', blockmapBuf],
        [feedName, 'feed', feedBuf],
      ] as const) {
        writeFileSync(join(versionDir, name), buf)
        bytesByName.set(name, buf)
        fileEntries.push({
          name,
          relativePath: `${version}/${name}`,
          sha256: sha256(buf),
          bytes: buf.length,
          kind,
        })
      }
    } else {
      const dmgName = `SeuOffice-${version}-arm64${suffix}.dmg`
      const zipName = `SeuOffice-${version}-arm64-mac${suffix}.zip`
      const blockmapName = `${zipName}.blockmap`
      const feedName = `${channel}-mac.yml`
      const dmgBuf = Buffer.from(`fake-mac-dmg-${version}-${channel}-bytes`)
      const zipBuf = Buffer.from(`fake-mac-zip-${version}-${channel}-bytes`)
      const blockmapBuf = Buffer.from(`fake-mac-blockmap-${version}-${channel}`)
      const feedBuf = Buffer.from(
        buildFeedYaml(version, [
          { url: zipName, content: zipBuf, blockMapSize: blockmapBuf.length },
          { url: dmgName, content: dmgBuf, blockMapSize: 64 },
        ]),
      )

      for (const [name, kind, buf] of [
        [dmgName, 'installer', dmgBuf],
        [zipName, 'archive', zipBuf],
        [blockmapName, 'blockmap', blockmapBuf],
        [feedName, 'feed', feedBuf],
      ] as const) {
        writeFileSync(join(versionDir, name), buf)
        bytesByName.set(name, buf)
        fileEntries.push({
          name,
          relativePath: `${version}/${name}`,
          sha256: sha256(buf),
          bytes: buf.length,
          kind,
        })
      }
    }

    channels.push({ channel, signing, files: fileEntries })
  }

  return { channels, bytesByName }
}

interface FixtureOptions {
  coBundledNext?: boolean
  candidateWorkflow?: string
  g6Workflow?: string
  g6Status?: string
  g6Conclusion?: string
  candidateConclusion?: string
  g6Artifacts?: Array<{ name: string; expired: boolean }>
  candidateArtifacts?: Array<{ name: string; expired: boolean }>
  mutateReceipt?: (receipt: Record<string, unknown>) => void
  mutateWinBundle?: (winDir: string) => void
  mutateMacBundle?: (macDir: string) => void
}

function createVerifiedFixture(options: FixtureOptions = {}) {
  const fixtureRoot = makeTempDir('seuoffice-g6-fixture-')
  const storeWin = join(fixtureRoot, 'store', 'rust-bundle-win')
  const storeMac = join(fixtureRoot, 'store', 'rust-bundle-mac')
  const storeReceipt = join(fixtureRoot, 'store', 'rust-migration-receipt')
  const workDir = join(fixtureRoot, 'work')
  const outputDir = join(fixtureRoot, 'dist')
  mkdirSync(storeWin, { recursive: true })
  mkdirSync(storeMac, { recursive: true })
  mkdirSync(storeReceipt, { recursive: true })

  const coBundled = Boolean(options.coBundledNext)
  const nextRunId = coBundled ? CANDIDATE_RUN : NEXT_RUN
  const nextDefSha = coBundled ? CANDIDATE_DEF_SHA : NEXT_DEF_SHA

  const winTarget = writePlatformVersionFiles(storeWin, 'win32', VERSION)
  const macTarget = writePlatformVersionFiles(storeMac, 'darwin', VERSION)

  const winNext = coBundled
    ? writePlatformVersionFiles(storeWin, 'win32', NEXT_VERSION)
    : writePlatformVersionFiles(makeTempDir('seuoffice-g6-next-win-'), 'win32', NEXT_VERSION)
  const macNext = coBundled
    ? writePlatformVersionFiles(storeMac, 'darwin', NEXT_VERSION)
    : writePlatformVersionFiles(makeTempDir('seuoffice-g6-next-mac-'), 'darwin', NEXT_VERSION)

  const winVersions = coBundled
    ? [
        { version: VERSION, channels: winTarget.channels },
        { version: NEXT_VERSION, channels: winNext.channels },
      ]
    : [{ version: VERSION, channels: winTarget.channels }]
  const macVersions = coBundled
    ? [
        { version: VERSION, channels: macTarget.channels },
        { version: NEXT_VERSION, channels: macNext.channels },
      ]
    : [{ version: VERSION, channels: macTarget.channels }]

  writeFileSync(
    join(storeWin, 'rust-bundle-manifest.json'),
    `${JSON.stringify(
      {
        schema: 'seuoffice-rust-bundle/v1',
        sourceSha: SOURCE_SHA,
        definitionSha: CANDIDATE_DEF_SHA,
        workflowRunId: CANDIDATE_RUN,
        platform: 'win32',
        arch: 'x64',
        versions: winVersions,
      },
      null,
      2,
    )}\n`,
  )
  writeFileSync(
    join(storeMac, 'rust-bundle-manifest.json'),
    `${JSON.stringify(
      {
        schema: 'seuoffice-rust-bundle/v1',
        sourceSha: SOURCE_SHA,
        definitionSha: CANDIDATE_DEF_SHA,
        workflowRunId: CANDIDATE_RUN,
        platform: 'darwin',
        arch: 'arm64',
        versions: macVersions,
      },
      null,
      2,
    )}\n`,
  )

  const makeToReceipt = (platform: 'win32' | 'darwin', channels: ChannelEntry[]) => ({
    runId: CANDIDATE_RUN,
    definitionSha: CANDIDATE_DEF_SHA,
    sourceSha: SOURCE_SHA,
    platform,
    arch: platform === 'win32' ? 'x64' : 'arm64',
    version: VERSION,
    channel: 'latest',
    artifact: platform === 'win32' ? 'rust-bundle-win' : 'rust-bundle-mac',
    channels,
  })
  const makeNextReceipt = (platform: 'win32' | 'darwin', channels: ChannelEntry[]) => ({
    runId: nextRunId,
    definitionSha: nextDefSha,
    sourceSha: SOURCE_SHA,
    platform,
    arch: platform === 'win32' ? 'x64' : 'arm64',
    version: NEXT_VERSION,
    channel: 'latest',
    artifact: platform === 'win32' ? 'rust-bundle-win' : 'rust-bundle-mac',
    channels,
  })

  const origins = ['v0.12.12', 'v0.12.51']
  const results: Array<{ platform: string; result: Record<string, unknown> }> = []
  for (const origin of origins) {
    results.push({
      platform: 'darwin',
      result: {
        from: origin,
        to: VERSION,
        next: NEXT_VERSION,
        passed: true,
        checks: [
          'profile-initially-absent',
          'seeded',
          'candidate-ui-data',
          'second-update-ui-data',
        ],
        toReceipt: makeToReceipt('darwin', macTarget.channels),
        nextReceipt: makeNextReceipt('darwin', macNext.channels),
      },
    })
    for (const fault of ['none', 'kill-installer', 'block-start', 'lock-file'] as const) {
      const steps: Array<{ step: string; data?: Record<string, unknown> }> = [
        { step: 'profile' },
        { step: 'installed' },
        { step: 'seeded' },
        { step: 'installer-started' },
        { step: 'after-install' },
        { step: 'checked' },
      ]
      if (fault === 'none') {
        steps.push(
          { step: 'installer-ended' },
          { step: 'second-update-download' },
          { step: 'second-update', data: { version: NEXT_VERSION } },
        )
      }
      if (fault === 'kill-installer') {
        steps.push({ step: 'installer-killed' }, { step: 'sign-in-recovery' })
      }
      if (fault === 'block-start') steps.push({ step: 'installer-ended' })
      if (fault === 'lock-file') steps.push({ step: 'file-held' }, { step: 'installer-ended' })
      results.push({
        platform: 'win32',
        result: {
          from: origin,
          to: VERSION,
          next: NEXT_VERSION,
          fault,
          passed: true,
          steps,
          toReceipt: makeToReceipt('win32', winTarget.channels),
          nextReceipt: makeNextReceipt('win32', winNext.channels),
        },
      })
    }
  }

  const receipt: Record<string, unknown> = {
    schema: 'seuoffice-rust-migration/v2',
    sourceSha: SOURCE_SHA,
    definitionSha: G6_DEF_SHA,
    workflowRunId: G6_RUN,
    candidateRunId: CANDIDATE_RUN,
    version: VERSION,
    next: {
      runId: nextRunId,
      version: NEXT_VERSION,
      sourceSha: SOURCE_SHA,
      definitionSha: nextDefSha,
      platforms: [
        {
          platform: 'win32',
          arch: 'x64',
          channel: 'latest',
          artifact: 'rust-bundle-win',
          channels: winNext.channels,
        },
        {
          platform: 'darwin',
          arch: 'arm64',
          channel: 'latest',
          artifact: 'rust-bundle-mac',
          channels: macNext.channels,
        },
      ],
    },
    origins,
    results,
    platforms: [
      { platform: 'win32', arch: 'x64', channels: winTarget.channels },
      { platform: 'darwin', arch: 'arm64', channels: macTarget.channels },
    ],
  }
  options.mutateReceipt?.(receipt)
  writeFileSync(
    join(storeReceipt, 'rust-migration-receipt.json'),
    `${JSON.stringify(receipt, null, 2)}\n`,
  )

  options.mutateWinBundle?.(storeWin)
  options.mutateMacBundle?.(storeMac)

  const downloads: Array<{ runId: string; name: string }> = []
  const g6Artifacts = options.g6Artifacts ?? [{ name: 'rust-migration-receipt', expired: false }]
  const candidateArtifacts = options.candidateArtifacts ?? [
    { name: 'rust-bundle-win', expired: false },
    { name: 'rust-bundle-mac', expired: false },
  ]

  const execGh = (args: string[]): string => {
    if (args[0] === 'api' && args[1] === `repos/${REPO}/actions/runs/${G6_RUN}`) {
      return JSON.stringify({
        id: Number(G6_RUN),
        repository: { full_name: REPO },
        head_repository: { full_name: REPO },
        path: options.g6Workflow ?? '.github/workflows/seuoffice-migration.yml',
        event: 'workflow_dispatch',
        status: options.g6Status ?? 'completed',
        conclusion: options.g6Conclusion ?? 'success',
        head_sha: G6_DEF_SHA,
      })
    }
    if (args[0] === 'api' && args[1] === `repos/${REPO}/actions/runs/${CANDIDATE_RUN}`) {
      return JSON.stringify({
        id: Number(CANDIDATE_RUN),
        repository: { full_name: REPO },
        head_repository: { full_name: REPO },
        path: options.candidateWorkflow ?? '.github/workflows/seuoffice-shell.yml',
        event: 'workflow_dispatch',
        status: 'completed',
        conclusion: options.candidateConclusion ?? 'success',
        head_sha: CANDIDATE_DEF_SHA,
      })
    }
    if (
      args[0] === 'api' &&
      args.includes(`repos/${REPO}/actions/runs/${G6_RUN}/artifacts?per_page=100`)
    ) {
      return JSON.stringify([{ artifacts: g6Artifacts }])
    }
    if (
      args[0] === 'api' &&
      args.includes(`repos/${REPO}/actions/runs/${CANDIDATE_RUN}/artifacts?per_page=100`)
    ) {
      return JSON.stringify([{ artifacts: candidateArtifacts }])
    }
    if (args[0] === 'run' && args[1] === 'download') {
      const runId = args[2]
      const name = args[args.indexOf('--name') + 1]
      const dir = args[args.indexOf('--dir') + 1]
      downloads.push({ runId, name })
      const sourceDir =
        name === 'rust-migration-receipt'
          ? storeReceipt
          : name === 'rust-bundle-win'
            ? storeWin
            : storeMac
      cpSync(sourceDir, dir, { recursive: true })
      return ''
    }
    throw new Error(`unexpected gh invocation: ${args.join(' ')}`)
  }

  const expectedBytes = new Map<string, Buffer>([
    ...winTarget.bytesByName.entries(),
    ...macTarget.bytesByName.entries(),
  ])

  return { workDir, outputDir, execGh, downloads, expectedBytes }
}

describe('verifyTauriG6Candidate (zero-rebuild G6-verified Tauri release gate)', () => {
  it('passes and copies the exact 14 G6-verified candidate bytes without rebuilding', async () => {
    const { workDir, outputDir, execGh, downloads, expectedBytes } = createVerifiedFixture()
    const summary = await verifyTauriG6Candidate({
      repo: REPO,
      version: VERSION,
      sourceSha: SOURCE_SHA,
      candidateRun: CANDIDATE_RUN,
      g6Run: G6_RUN,
      workDir,
      output: outputDir,
      execGh,
    })

    expect(summary.mode).toBe('publish')
    if (summary.mode !== 'publish') throw new Error('expected publish summary')
    expect(summary.files).toHaveLength(14)
    expect(downloads).toEqual([
      { runId: G6_RUN, name: 'rust-migration-receipt' },
      { runId: CANDIDATE_RUN, name: 'rust-bundle-win' },
      { runId: CANDIDATE_RUN, name: 'rust-bundle-mac' },
    ])
    for (const [name, original] of expectedBytes) {
      const copied = readFileSync(join(outputDir, name))
      expect(copied.equals(original)).toBe(true)
    }
  })

  it('supports co-bundled candidate runs (target + next version) and copies only the target 14 files', async () => {
    const { workDir, outputDir, execGh, expectedBytes } = createVerifiedFixture({
      coBundledNext: true,
      candidateWorkflow: '.github/workflows/seuoffice-desktop.yml',
    })
    const summary = await verifyTauriG6Candidate({
      repo: REPO,
      version: VERSION,
      sourceSha: SOURCE_SHA,
      candidateRun: CANDIDATE_RUN,
      g6Run: G6_RUN,
      workDir,
      output: outputDir,
      execGh,
    })

    expect(summary.mode).toBe('publish')
    if (summary.mode !== 'publish') throw new Error('expected publish summary')
    expect(summary.files).toHaveLength(14)
    expect(existsSync(join(outputDir, `SeuOffice-Setup-${NEXT_VERSION}.exe`))).toBe(false)
    for (const [name, original] of expectedBytes) {
      expect(readFileSync(join(outputDir, name)).equals(original)).toBe(true)
    }
  })

  it('preflight validates G6 receipt and run metadata without downloading binary bundles', async () => {
    const { workDir, execGh, downloads } = createVerifiedFixture()
    const summary = await verifyTauriG6Candidate({
      repo: REPO,
      version: VERSION,
      sourceSha: SOURCE_SHA,
      candidateRun: CANDIDATE_RUN,
      g6Run: G6_RUN,
      workDir,
      preflight: true,
      execGh,
    })

    expect(summary.mode).toBe('preflight')
    if (summary.mode !== 'preflight') throw new Error('expected preflight summary')
    expect(summary.expectedFileCount).toBe(14)
    expect(downloads).toEqual([{ runId: G6_RUN, name: 'rust-migration-receipt' }])
  })

  it('fails closed when candidate_run or g6_run is missing, equal, or points to another repository', async () => {
    const { workDir, outputDir, execGh } = createVerifiedFixture()
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: '',
        g6Run: G6_RUN,
        workDir,
        output: outputDir,
        execGh,
      }),
    ).rejects.toThrow(/invalid arguments/)

    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: CANDIDATE_RUN,
        workDir,
        output: outputDir,
        execGh,
      }),
    ).rejects.toThrow(/invalid arguments/)

    await expect(
      verifyTauriG6Candidate({
        repo: 'seuput-inc/seuoffice-tauri-releases',
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir,
        output: outputDir,
        execGh,
      }),
    ).rejects.toThrow(/release repository must be seuput-inc\/seuoffice/)
  })

  it('rejects missing rust-migration-receipt when only migration-baseline exists', async () => {
    const { workDir, outputDir, execGh } = createVerifiedFixture({
      g6Artifacts: [{ name: 'migration-baseline', expired: false }],
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir,
        output: outputDir,
        execGh,
      }),
    ).rejects.toThrow(/migration-baseline is non-promotable/)
  })

  it('rejects non-promotable or baseline-schema receipts even if uploaded under rust-migration-receipt', async () => {
    const baselineFixture = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        receipt.schema = 'seuoffice-migration-baseline/v1'
        receipt.g6 = 'NOT_TESTED'
        receipt.promotable = false
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: baselineFixture.workDir,
        output: baselineFixture.outputDir,
        execGh: baselineFixture.execGh,
      }),
    ).rejects.toThrow(/not promotable/)

    const blockedFixture = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        receipt.g6 = 'BLOCKED'
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: blockedFixture.workDir,
        output: blockedFixture.outputDir,
        execGh: blockedFixture.execGh,
      }),
    ).rejects.toThrow(/not promotable/)
  })

  it('rejects version, sourceSha, or candidateRunId mismatch against the G6 receipt', async () => {
    const { workDir, outputDir, execGh } = createVerifiedFixture()
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: '0.13.9',
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir,
        output: outputDir,
        execGh,
      }),
    ).rejects.toThrow(/invalid migration receipt identity/)

    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: '9999999999999999999999999999999999999999',
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir,
        output: outputDir,
        execGh,
      }),
    ).rejects.toThrow(/invalid migration receipt identity/)
  })

  it('rejects tampered candidate bytes (SHA-256 mismatch) and writes nothing to output', async () => {
    const { workDir, outputDir, execGh } = createVerifiedFixture({
      mutateWinBundle: (winDir) => {
        const exePath = join(winDir, VERSION, `SeuOffice-Setup-${VERSION}.exe`)
        const original = readFileSync(exePath)
        const tampered = Buffer.from(original)
        tampered[0] ^= 0xff
        writeFileSync(exePath, tampered)
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir,
        output: outputDir,
        execGh,
      }),
    ).rejects.toThrow(/hash mismatch/)
    expect(existsSync(outputDir)).toBe(false)
  })

  it('rejects receipt vs manifest SHA-256 disagreement', async () => {
    const { workDir, outputDir, execGh } = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        const platforms = receipt.platforms as Array<{
          platform: string
          channels: ChannelEntry[]
        }>
        const mac = platforms.find((item) => item.platform === 'darwin')!
        mac.channels[0].files[0].sha256 = 'f'.repeat(64)
        for (const row of receipt.results as Array<{
          platform: string
          result: { toReceipt: { channels: ChannelEntry[] } }
        }>) {
          if (row.platform === 'darwin') {
            row.result.toReceipt.channels[0].files[0].sha256 = 'f'.repeat(64)
          }
        }
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir,
        output: outputDir,
        execGh,
      }),
    ).rejects.toThrow(/migration receipt mismatch/)
    expect(existsSync(outputDir)).toBe(false)
  })

  it('rejects loopback QA artifacts and loopback producer workflows', async () => {
    const loopbackCandidate = createVerifiedFixture({
      candidateWorkflow: '.github/workflows/seuoffice-migration.yml',
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: loopbackCandidate.workDir,
        output: loopbackCandidate.outputDir,
        execGh: loopbackCandidate.execGh,
      }),
    ).rejects.toThrow(/not a completed successful Tauri candidate dispatch/)

    const loopbackArtifact = createVerifiedFixture({
      candidateArtifacts: [
        { name: 'rust-bundle-win', expired: false },
        { name: 'rust-bundle-mac', expired: false },
        { name: 'rust-qa-loopback-win', expired: false },
      ],
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: loopbackArtifact.workDir,
        output: loopbackArtifact.outputDir,
        execGh: loopbackArtifact.execGh,
      }),
    ).rejects.toThrow(/non-promotable artifact "rust-qa-loopback-win"/)

    const loopbackG6 = createVerifiedFixture({
      g6Artifacts: [
        { name: 'rust-migration-receipt', expired: false },
        { name: 'g6-loopback-suffix-macos-15-latest-none-first', expired: false },
      ],
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: loopbackG6.workDir,
        output: loopbackG6.outputDir,
        execGh: loopbackG6.execGh,
      }),
    ).rejects.toThrow(/non-promotable artifact/)
  })

  it('rejects failed or incomplete G6 migration runs and unexpected extra candidate files', async () => {
    const failedRun = createVerifiedFixture({ g6Conclusion: 'failure' })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: failedRun.workDir,
        output: failedRun.outputDir,
        execGh: failedRun.execGh,
      }),
    ).rejects.toThrow(/not a completed successful/)

    const extraFile = createVerifiedFixture({
      mutateMacBundle: (macDir) => {
        writeFileSync(join(macDir, VERSION, `SeuOffice-${VERSION}-arm64-qa-loopback.dmg`), 'extra')
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        sourceSha: SOURCE_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: extraFile.workDir,
        output: extraFile.outputDir,
        execGh: extraFile.execGh,
      }),
    ).rejects.toThrow(/unexpected files/)
  })
})

describe('seuoffice-desktop.yml and release guide alignment', () => {
  const workflow = readFileSync(join(ROOT, '.github/workflows/seuoffice-desktop.yml'), 'utf8')
  const releaseDoc = readFileSync(join(ROOT, 'docs/seuoffice/판-내기.md'), 'utf8')

  it('matches workflow inputs and CLI commands 100% between workflow and docs/seuoffice/판-내기.md', () => {
    for (const input of ['release', 'shell', 'candidate_run', 'g6_run']) {
      expect(workflow).toMatch(new RegExp(`^\\s+${input}:\\s*$`, 'm'))
    }
    expect(releaseDoc).toContain('-f release=true')
    expect(releaseDoc).toContain('-f shell=tauri')
    expect(releaseDoc).toContain('-f candidate_run=')
    expect(releaseDoc).toContain('-f g6_run=')
    expect(releaseDoc).toContain('scripts/verify-tauri-g6-candidate.mjs')
    expect(releaseDoc).toContain('tools/verify-rust-release.mjs')
    expect(releaseDoc).toContain('seuput-inc/seuoffice')
  })

  it('skips rust_bundle on Tauri release runs and preserves Electron release compatibility', () => {
    const versionJob = workflow.slice(
      workflow.indexOf('  version:'),
      workflow.indexOf('  rust_bundle:'),
    )
    expect(versionJob).toContain('Preflight G6 receipt and candidate run (Tauri release)')
    expect(versionJob).toContain('node scripts/verify-tauri-g6-candidate.mjs')
    expect(versionJob).toContain('--preflight')

    const rustBundleJob = workflow.slice(
      workflow.indexOf('  rust_bundle:'),
      workflow.indexOf('  windows:'),
    )
    expect(rustBundleJob).toContain(
      "if: needs.version.outputs.publish != 'true' && (needs.version.outputs.shell == 'tauri' || inputs.candidate_version != '')",
    )

    const releaseJob = workflow.slice(workflow.indexOf('  release:'))
    expect(releaseJob).toContain(
      "(needs.version.outputs.shell == 'tauri' && needs.rust_bundle.result == 'skipped')",
    )
    expect(releaseJob).toContain(
      "(needs.version.outputs.shell != 'tauri' && needs.windows.result == 'success' && needs.mac.result == 'success')",
    )
    expect(releaseJob).toContain('node scripts/verify-tauri-g6-candidate.mjs')
    expect(releaseJob).not.toContain('gh run download "$GITHUB_RUN_ID" --name rust-bundle-')
    expect(releaseJob).toContain('gh run download "$GITHUB_RUN_ID" --name seuoffice-windows-x64')
    expect(releaseJob).toContain('gh run download "$GITHUB_RUN_ID" --name seuoffice-mac-arm64')
    expect(releaseJob).toContain('test "$GH_REPO" = seuput-inc/seuoffice')
  })
})
