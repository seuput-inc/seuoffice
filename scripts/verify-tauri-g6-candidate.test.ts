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
import { buildG6ReleaseReceipt } from './build-g6-release-receipt.mjs'
import { verifyTauriG6Candidate } from './verify-tauri-g6-candidate.mjs'

const ROOT = join(import.meta.dirname, '..')
const REPO = 'seuput-inc/seuoffice'
const TRUSTED_SHA = '1111111111111111111111111111111111111111'
const UNTRUSTED_SHA = '9999999999999999999999999999999999999999'
const NEXT_DEF_SHA = '4444444444444444444444444444444444444444'
const VERSION = '0.13.0'
const NEXT_VERSION = '0.13.1'
const CANDIDATE_RUN = '90001'
const G6_RUN = '90002'
const NEXT_RUN = '90003'
const ORIGINS = ['v0.12.12', 'v0.12.61'] as const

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

function makeWinSteps(
  origin: string,
  fault: 'none' | 'kill-installer' | 'block-start' | 'lock-file',
) {
  const originVersion = origin.replace(/^v/, '')
  const expectedVersion = fault === 'none' ? VERSION : originVersion
  const steps: Array<{ step: string; data?: Record<string, unknown> }> = [
    {
      step: 'profile',
      data: { location: 'ephemeral runner default profile', initiallyAbsent: true },
    },
    { step: 'installed', data: { exit: 0, version: originVersion } },
    { step: 'seeded', data: { marker: 'seed' } },
    { step: 'installer-started', data: { path: 'C:\\temp\\SeuOffice-Setup.exe', seconds: 1.2 } },
  ]
  if (fault === 'none') {
    steps.push(
      { step: 'installer-ended', data: { exit: 0, answered: [], seconds: 4.5 } },
      { step: 'after-install', data: { version: expectedVersion, appStartedByInstaller: true } },
      { step: 'checked', data: { version: expectedVersion } },
      {
        step: 'second-update-download',
        data: {
          blockMap: true,
          wholeFile: false,
          rangeRequests: 4,
          rangeBytes: 12000,
          installerBytes: 500000,
        },
      },
      { step: 'second-update', data: { version: NEXT_VERSION } },
    )
  } else if (fault === 'kill-installer') {
    steps.push(
      { step: 'installer-killed', data: {} },
      {
        step: 'sign-in-recovery',
        data: { registered: true, exit: 0, scriptLeft: false, previousLeft: false },
      },
      { step: 'after-install', data: { version: expectedVersion, appStartedByInstaller: false } },
      { step: 'checked', data: { version: expectedVersion } },
    )
  } else if (fault === 'block-start') {
    steps.push(
      { step: 'installer-ended', data: { exit: 1, answered: [], seconds: 5.1 } },
      { step: 'after-install', data: { version: expectedVersion, appStartedByInstaller: false } },
      { step: 'checked', data: { version: expectedVersion } },
    )
  } else if (fault === 'lock-file') {
    steps.push(
      {
        step: 'file-held',
        data: {
          path: 'C:\\Users\\runner\\AppData\\Local\\Programs\\SeuOffice\\resources\\app.asar',
        },
      },
      {
        step: 'installer-ended',
        data: { exit: 5, answered: ['SeuOffice: installed version stays as it is'], seconds: 2.4 },
      },
      { step: 'after-install', data: { version: expectedVersion, appStartedByInstaller: true } },
      { step: 'checked', data: { version: expectedVersion } },
    )
  }
  return steps
}

interface FixtureOptions {
  coBundledNext?: boolean
  candidateWorkflow?: string
  g6Workflow?: string
  g6Branch?: string
  candidateBranch?: string
  g6HeadSha?: string
  candidateHeadSha?: string
  g6HeadRepo?: string
  candidateHeadRepo?: string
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
  const storeResults = join(fixtureRoot, 'store', 'migration-results')
  const storeReceipt = join(fixtureRoot, 'store', 'rust-migration-receipt')
  const workDir = join(fixtureRoot, 'work')
  const outputDir = join(fixtureRoot, 'dist')
  mkdirSync(storeWin, { recursive: true })
  mkdirSync(storeMac, { recursive: true })
  mkdirSync(storeResults, { recursive: true })
  mkdirSync(storeReceipt, { recursive: true })

  const coBundled = Boolean(options.coBundledNext)
  const candidateDefSha = options.candidateHeadSha ?? TRUSTED_SHA
  const g6DefSha = options.g6HeadSha ?? TRUSTED_SHA
  const nextRunId = coBundled ? CANDIDATE_RUN : NEXT_RUN
  const nextDefSha = coBundled ? candidateDefSha : NEXT_DEF_SHA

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
        sourceSha: TRUSTED_SHA,
        definitionSha: candidateDefSha,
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
        sourceSha: TRUSTED_SHA,
        definitionSha: candidateDefSha,
        workflowRunId: CANDIDATE_RUN,
        platform: 'darwin',
        arch: 'arm64',
        versions: macVersions,
      },
      null,
      2,
    )}\n`,
  )

  const makeToReceipt = (
    platform: 'win32' | 'darwin',
    channel: 'latest' | 'stable',
    channels: ChannelEntry[],
  ) => ({
    runId: CANDIDATE_RUN,
    definitionSha: candidateDefSha,
    sourceSha: TRUSTED_SHA,
    platform,
    arch: platform === 'win32' ? 'x64' : 'arm64',
    version: VERSION,
    channel,
    artifact: platform === 'win32' ? 'rust-bundle-win' : 'rust-bundle-mac',
    channels,
  })
  const makeNextReceipt = (
    platform: 'win32' | 'darwin',
    channel: 'latest' | 'stable',
    channels: ChannelEntry[],
  ) => ({
    runId: nextRunId,
    definitionSha: nextDefSha,
    sourceSha: TRUSTED_SHA,
    platform,
    arch: platform === 'win32' ? 'x64' : 'arm64',
    version: NEXT_VERSION,
    channel,
    artifact: platform === 'win32' ? 'rust-bundle-win' : 'rust-bundle-mac',
    channels,
  })

  for (const origin of ORIGINS) {
    for (const channel of ['latest', 'stable'] as const) {
      const macDir = join(storeResults, `migration-mac-${origin}-${channel}`)
      mkdirSync(macDir, { recursive: true })
      writeFileSync(
        join(macDir, 'result.json'),
        `${JSON.stringify(
          {
            from: origin,
            to: VERSION,
            next: NEXT_VERSION,
            passed: true,
            checks: [
              'profile-initially-absent',
              'seeded',
              'candidate-ui-data',
              'second-update-ui-data',
              'clean-document-update',
              'unsaved-document-prompt',
              'unsaved-text-kept',
            ],
            toReceipt: makeToReceipt('darwin', channel, macTarget.channels),
            nextReceipt: makeNextReceipt('darwin', channel, macNext.channels),
          },
          null,
          2,
        )}\n`,
      )

      for (const fault of ['none', 'kill-installer', 'block-start', 'lock-file'] as const) {
        const winDir = join(storeResults, `migration-windows-${origin}-${channel}-${fault}`)
        mkdirSync(winDir, { recursive: true })
        writeFileSync(
          join(winDir, 'result.json'),
          `${JSON.stringify(
            {
              from: origin,
              to: VERSION,
              next: NEXT_VERSION,
              fault,
              passed: true,
              steps: makeWinSteps(origin, fault),
              toReceipt: makeToReceipt('win32', channel, winTarget.channels),
              nextReceipt: makeNextReceipt('win32', channel, winNext.channels),
            },
            null,
            2,
          )}\n`,
        )
      }
    }
  }

  // Produce the receipt through the real buildG6ReleaseReceipt generator.
  const receiptPath = join(storeReceipt, 'rust-migration-receipt.json')
  const receipt = buildG6ReleaseReceipt({
    resultsDir: storeResults,
    outputPath: receiptPath,
    repository: REPO,
    ref: `refs/heads/${options.g6Branch && ['main', 'integration/tauri-first-candidate'].includes(options.g6Branch) ? options.g6Branch : 'main'}`,
    eventName: 'workflow_dispatch',
    from: [...ORIGINS],
    oldest: ORIGINS[0],
    previous: ORIGINS[1],
    channels: ['latest', 'stable'],
    candidateRunId: CANDIDATE_RUN,
    version: VERSION,
    sourceSha: TRUSTED_SHA,
    nextRunId,
    nextVersion: NEXT_VERSION,
    nextSourceSha: TRUSTED_SHA,
    workflowRunId: G6_RUN,
    definitionSha: g6DefSha,
  }) as unknown as Record<string, unknown>

  if (options.mutateReceipt) {
    options.mutateReceipt(receipt)
    writeFileSync(receiptPath, `${JSON.stringify(receipt, null, 2)}\n`)
  }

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
        head_repository: { full_name: options.g6HeadRepo ?? REPO },
        head_branch: options.g6Branch ?? 'main',
        path: options.g6Workflow ?? '.github/workflows/seuoffice-migration.yml',
        event: 'workflow_dispatch',
        status: options.g6Status ?? 'completed',
        conclusion: options.g6Conclusion ?? 'success',
        head_sha: g6DefSha,
      })
    }
    if (args[0] === 'api' && args[1] === `repos/${REPO}/actions/runs/${CANDIDATE_RUN}`) {
      return JSON.stringify({
        id: Number(CANDIDATE_RUN),
        repository: { full_name: REPO },
        head_repository: { full_name: options.candidateHeadRepo ?? REPO },
        head_branch: options.candidateBranch ?? 'main',
        path: options.candidateWorkflow ?? '.github/workflows/seuoffice-shell.yml',
        event: 'workflow_dispatch',
        status: 'completed',
        conclusion: options.candidateConclusion ?? 'success',
        head_sha: candidateDefSha,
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

  return { storeResults, workDir, outputDir, execGh, downloads, expectedBytes }
}

describe('buildG6ReleaseReceipt (P0-1 promotable G6 receipt issuance)', () => {
  it('refuses to issue a receipt when only one channel is tested or a rollback fault fails', () => {
    const { storeResults } = createVerifiedFixture()
    const out = join(makeTempDir('seuoffice-receipt-out-'), 'rust-migration-receipt.json')

    expect(() =>
      buildG6ReleaseReceipt({
        resultsDir: storeResults,
        outputPath: out,
        repository: REPO,
        ref: 'refs/heads/main',
        eventName: 'workflow_dispatch',
        from: [...ORIGINS],
        oldest: ORIGINS[0],
        previous: ORIGINS[1],
        channels: ['latest'],
        candidateRunId: CANDIDATE_RUN,
        version: VERSION,
        sourceSha: TRUSTED_SHA,
        nextRunId: NEXT_RUN,
        nextVersion: NEXT_VERSION,
        nextSourceSha: TRUSTED_SHA,
        workflowRunId: G6_RUN,
        definitionSha: TRUSTED_SHA,
      }),
    ).toThrow(/both latest and stable channels/)
    expect(existsSync(out)).toBe(false)

    // Corrupt a Windows lock-file rollback result (exit != 5).
    const lockFileResultPath = join(
      storeResults,
      `migration-windows-${ORIGINS[0]}-stable-lock-file`,
      'result.json',
    )
    const lockResult = JSON.parse(readFileSync(lockFileResultPath, 'utf8'))
    const ended = lockResult.steps.find((s: { step: string }) => s.step === 'installer-ended')
    ended.data.exit = 0
    writeFileSync(lockFileResultPath, `${JSON.stringify(lockResult, null, 2)}\n`)

    expect(() =>
      buildG6ReleaseReceipt({
        resultsDir: storeResults,
        outputPath: out,
        repository: REPO,
        ref: 'refs/heads/main',
        eventName: 'workflow_dispatch',
        from: [...ORIGINS],
        oldest: ORIGINS[0],
        previous: ORIGINS[1],
        channels: ['latest', 'stable'],
        candidateRunId: CANDIDATE_RUN,
        version: VERSION,
        sourceSha: TRUSTED_SHA,
        nextRunId: NEXT_RUN,
        nextVersion: NEXT_VERSION,
        nextSourceSha: TRUSTED_SHA,
        workflowRunId: G6_RUN,
        definitionSha: TRUSTED_SHA,
      }),
    ).toThrow(/lock-file exit 5/)
    expect(existsSync(out)).toBe(false)
  })

  it('refuses to issue a receipt from an unapproved branch', () => {
    const { storeResults } = createVerifiedFixture()
    const out = join(makeTempDir('seuoffice-receipt-branch-'), 'rust-migration-receipt.json')
    expect(() =>
      buildG6ReleaseReceipt({
        resultsDir: storeResults,
        outputPath: out,
        repository: REPO,
        ref: 'refs/heads/feat/untrusted',
        eventName: 'workflow_dispatch',
        from: [...ORIGINS],
        oldest: ORIGINS[0],
        previous: ORIGINS[1],
        channels: ['latest', 'stable'],
        candidateRunId: CANDIDATE_RUN,
        version: VERSION,
        sourceSha: TRUSTED_SHA,
        nextRunId: NEXT_RUN,
        nextVersion: NEXT_VERSION,
        nextSourceSha: TRUSTED_SHA,
        workflowRunId: G6_RUN,
        definitionSha: TRUSTED_SHA,
      }),
    ).toThrow(/approved release or candidate branch/)
    expect(existsSync(out)).toBe(false)
  })
})

describe('verifyTauriG6Candidate (P0-1 & P0-2 zero-rebuild G6-verified Tauri release gate)', () => {
  it('passes end-to-end with dual-channel + rollback PASS receipt and copies the exact 14 bytes', async () => {
    const { workDir, outputDir, execGh, downloads, expectedBytes } = createVerifiedFixture()
    const summary = await verifyTauriG6Candidate({
      repo: REPO,
      version: VERSION,
      expectedSha: TRUSTED_SHA,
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
      expect(readFileSync(join(outputDir, name)).equals(original)).toBe(true)
    }
  })

  it('supports co-bundled candidate runs on integration/tauri-first-candidate and copies only target 14 files', async () => {
    const { workDir, outputDir, execGh, expectedBytes } = createVerifiedFixture({
      coBundledNext: true,
      candidateWorkflow: '.github/workflows/seuoffice-desktop.yml',
      candidateBranch: 'integration/tauri-first-candidate',
      g6Branch: 'integration/tauri-first-candidate',
    })
    const summary = await verifyTauriG6Candidate({
      repo: REPO,
      version: VERSION,
      sourceSha: TRUSTED_SHA,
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

  it('preflight validates G6 receipt and trusted commit without downloading binary bundles', async () => {
    const { workDir, execGh, downloads } = createVerifiedFixture()
    const summary = await verifyTauriG6Candidate({
      repo: REPO,
      version: VERSION,
      expectedSha: TRUSTED_SHA,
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

  it('rejects FAILED, NOT_TESTED, SKIPPED, or missing status fields at top level and per result (P0-2)', async () => {
    for (const badStatus of ['FAILED', 'NOT_TESTED', 'SKIPPED', 'BLOCKED', undefined]) {
      const topG6 = createVerifiedFixture({
        mutateReceipt: (receipt) => {
          receipt.g6 = badStatus
        },
      })
      await expect(
        verifyTauriG6Candidate({
          repo: REPO,
          version: VERSION,
          expectedSha: TRUSTED_SHA,
          candidateRun: CANDIDATE_RUN,
          g6Run: G6_RUN,
          workDir: topG6.workDir,
          output: topG6.outputDir,
          execGh: topG6.execGh,
        }),
      ).rejects.toThrow(/did not explicitly PASS/)

      const topStatus = createVerifiedFixture({
        mutateReceipt: (receipt) => {
          receipt.status = badStatus
        },
      })
      await expect(
        verifyTauriG6Candidate({
          repo: REPO,
          version: VERSION,
          expectedSha: TRUSTED_SHA,
          candidateRun: CANDIDATE_RUN,
          g6Run: G6_RUN,
          workDir: topStatus.workDir,
          output: topStatus.outputDir,
          execGh: topStatus.execGh,
        }),
      ).rejects.toThrow(/did not explicitly PASS/)

      const rowStatus = createVerifiedFixture({
        mutateReceipt: (receipt) => {
          const rows = receipt.results as Array<Record<string, unknown>>
          rows[0].status = badStatus
        },
      })
      await expect(
        verifyTauriG6Candidate({
          repo: REPO,
          version: VERSION,
          expectedSha: TRUSTED_SHA,
          candidateRun: CANDIDATE_RUN,
          g6Run: G6_RUN,
          workDir: rowStatus.workDir,
          output: rowStatus.outputDir,
          execGh: rowStatus.execGh,
        }),
      ).rejects.toThrow(/did not PASS/)
    }

    const missingPromotable = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        delete receipt.promotable
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: missingPromotable.workDir,
        output: missingPromotable.outputDir,
        execGh: missingPromotable.execGh,
      }),
    ).rejects.toThrow(/not promotable/)
  })

  it('rejects single-channel receipts and missing or unverified Windows rollback fault evidence (P0-2)', async () => {
    const missingStable = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        receipt.channels = ['latest']
        receipt.results = (receipt.results as Array<{ channel: string }>).filter(
          (item) => item.channel === 'latest',
        )
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: missingStable.workDir,
        output: missingStable.outputDir,
        execGh: missingStable.execGh,
      }),
    ).rejects.toThrow(/invalid migration receipt identity or coverage/)

    const badKillRollback = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        const rows = receipt.results as Array<{
          platform: string
          fault?: string
          result: { steps?: Array<{ step: string; data?: Record<string, unknown> }> }
        }>
        const killRow = rows.find((r) => r.platform === 'win32' && r.fault === 'kill-installer')!
        const recovery = killRow.result.steps!.find((s) => s.step === 'sign-in-recovery')!
        recovery.data = { registered: true, exit: 0, scriptLeft: false, previousLeft: true }
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: badKillRollback.workDir,
        output: badKillRollback.outputDir,
        execGh: badKillRollback.execGh,
      }),
    ).rejects.toThrow(/incomplete sign-in-recovery rollback/)

    const missingBlockmapProof = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        const rows = receipt.results as Array<{
          platform: string
          fault?: string
          result: { steps?: Array<{ step: string; data?: Record<string, unknown> }> }
        }>
        const normalRow = rows.find((r) => r.platform === 'win32' && r.fault === 'none')!
        const dl = normalRow.result.steps!.find((s) => s.step === 'second-update-download')!
        dl.data = {
          blockMap: true,
          wholeFile: true,
          rangeRequests: 0,
          rangeBytes: 0,
          installerBytes: 500,
        }
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: missingBlockmapProof.workDir,
        output: missingBlockmapProof.outputDir,
        execGh: missingBlockmapProof.execGh,
      }),
    ).rejects.toThrow(/differential blockmap download evidence/)
  })

  it('rejects untrusted expectedSha, unapproved branches, fork origins, and disallowed workflows (P0-2)', async () => {
    // Forgery test: g6_run ran on an untrusted commit whose head_sha differs from trusted expectedSha,
    // even if the receipt itself claims definitionSha === g6_run.head_sha.
    const wrongG6Sha = createVerifiedFixture({ g6HeadSha: UNTRUSTED_SHA })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: wrongG6Sha.workDir,
        output: wrongG6Sha.outputDir,
        execGh: wrongG6Sha.execGh,
      }),
    ).rejects.toThrow(/at trusted commit/)

    const wrongCandidateSha = createVerifiedFixture({ candidateHeadSha: UNTRUSTED_SHA })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: wrongCandidateSha.workDir,
        output: wrongCandidateSha.outputDir,
        execGh: wrongCandidateSha.execGh,
      }),
    ).rejects.toThrow(/at trusted commit/)

    const untrustedG6Branch = createVerifiedFixture({ g6Branch: 'feat/forged-receipt' })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: untrustedG6Branch.workDir,
        output: untrustedG6Branch.outputDir,
        execGh: untrustedG6Branch.execGh,
      }),
    ).rejects.toThrow(/approved branch/)

    const untrustedCandidateBranch = createVerifiedFixture({ candidateBranch: 'feat/unreviewed' })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: untrustedCandidateBranch.workDir,
        output: untrustedCandidateBranch.outputDir,
        execGh: untrustedCandidateBranch.execGh,
      }),
    ).rejects.toThrow(/approved branch/)

    const forkOrigin = createVerifiedFixture({ g6HeadRepo: 'attacker/seuoffice' })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: forkOrigin.workDir,
        output: forkOrigin.outputDir,
        execGh: forkOrigin.execGh,
      }),
    ).rejects.toThrow(/does not match a completed successful/)

    const wrongG6Workflow = createVerifiedFixture({ g6Workflow: '.github/workflows/ci.yml' })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: wrongG6Workflow.workDir,
        output: wrongG6Workflow.outputDir,
        execGh: wrongG6Workflow.execGh,
      }),
    ).rejects.toThrow(/does not match a completed successful/)

    const loopbackCandidate = createVerifiedFixture({
      candidateWorkflow: '.github/workflows/seuoffice-migration.yml',
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: loopbackCandidate.workDir,
        output: loopbackCandidate.outputDir,
        execGh: loopbackCandidate.execGh,
      }),
    ).rejects.toThrow(/does not match a completed successful Tauri candidate dispatch/)
  })

  it('rejects invalid repos, missing receipts, loopback artifacts, and tampered bytes', async () => {
    const base = createVerifiedFixture()
    await expect(
      verifyTauriG6Candidate({
        repo: 'seuput-inc/seuoffice-tauri-releases',
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: base.workDir,
        output: base.outputDir,
        execGh: base.execGh,
      }),
    ).rejects.toThrow(/release repository must be seuput-inc\/seuoffice/)

    const baselineOnly = createVerifiedFixture({
      g6Artifacts: [{ name: 'migration-baseline', expired: false }],
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: baselineOnly.workDir,
        output: baselineOnly.outputDir,
        execGh: baselineOnly.execGh,
      }),
    ).rejects.toThrow(/migration-baseline is non-promotable/)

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
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: loopbackArtifact.workDir,
        output: loopbackArtifact.outputDir,
        execGh: loopbackArtifact.execGh,
      }),
    ).rejects.toThrow(/non-promotable artifact "rust-qa-loopback-win"/)

    const tampered = createVerifiedFixture({
      mutateWinBundle: (winDir) => {
        const exePath = join(winDir, VERSION, `SeuOffice-Setup-${VERSION}.exe`)
        const buf = Buffer.from(readFileSync(exePath))
        buf[0] ^= 0xff
        writeFileSync(exePath, buf)
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: tampered.workDir,
        output: tampered.outputDir,
        execGh: tampered.execGh,
      }),
    ).rejects.toThrow(/hash mismatch/)
    expect(existsSync(tampered.outputDir)).toBe(false)
  })
})

describe('seuoffice-migration.yml, seuoffice-desktop.yml, and release guide alignment', () => {
  const migrationWorkflow = readFileSync(
    join(ROOT, '.github/workflows/seuoffice-migration.yml'),
    'utf8',
  )
  const desktopWorkflow = readFileSync(
    join(ROOT, '.github/workflows/seuoffice-desktop.yml'),
    'utf8',
  )
  const releaseDoc = readFileSync(join(ROOT, 'docs/seuoffice/판-내기.md'), 'utf8')

  it('issues rust-migration-receipt from seuoffice-migration.yml only after dual-OS dual-channel rollback jobs pass', () => {
    expect(migrationWorkflow).toContain('channels=\'["latest","stable"]\'')
    expect(migrationWorkflow).toContain('channel: ${{ fromJSON(needs.resolve.outputs.channels) }}')
    expect(migrationWorkflow).toContain('node scripts/build-g6-release-receipt.mjs')
    expect(migrationWorkflow).toContain('name: rust-migration-receipt')
    expect(migrationWorkflow).not.toContain('name: migration-baseline')
    const receiptJob = migrationWorkflow.slice(migrationWorkflow.indexOf('  release-receipt:'))
    expect(receiptJob).toContain('needs: [resolve, windows, mac]')
    expect(receiptJob).toContain('!inputs.loopback_bridge')
    expect(receiptJob).toContain('!inputs.produce_loopback_bundle')
    expect(receiptJob).toContain('!inputs.bridge_provenance_only')
    expect(receiptJob).toContain("inputs.to_run != ''")
  })

  it('matches workflow inputs and CLI commands 100% between workflows and docs/seuoffice/판-내기.md', () => {
    for (const input of ['release', 'shell', 'candidate_run', 'g6_run']) {
      expect(desktopWorkflow).toMatch(new RegExp(`^\\s+${input}:\\s*$`, 'm'))
    }
    expect(releaseDoc).toContain('-f release=true')
    expect(releaseDoc).toContain('-f shell=tauri')
    expect(releaseDoc).toContain('-f candidate_run=')
    expect(releaseDoc).toContain('-f g6_run=')
    expect(releaseDoc).toContain('scripts/build-g6-release-receipt.mjs')
    expect(releaseDoc).toContain('scripts/verify-tauri-g6-candidate.mjs')
    expect(releaseDoc).toContain('tools/verify-rust-release.mjs')
    expect(releaseDoc).toContain('seuput-inc/seuoffice')
  })
})
