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

const WIN_INSTALL_DIR = 'C:\\Users\\runner\\AppData\\Local\\Programs\\SeuOffice'
const LOCK_FILE_NOTICE =
  'SeuOffice Setup : Nullsoft Install System v3.13  Installing  A file of the installed version is in use. The installed version stays.'

function makeWinSteps(
  origin: string,
  fault: 'none' | 'kill-installer' | 'block-start' | 'lock-file',
  channel: 'latest' | 'stable' = 'latest',
) {
  const originVersion = origin.replace(/^v/, '')
  const expectedVersion = fault === 'none' ? VERSION : originVersion
  const installerName = `SeuOffice-Setup-${VERSION}${channel === 'stable' ? '-stable' : ''}.exe`
  const steps: Array<{ step: string; data?: Record<string, unknown> }> = [
    {
      step: 'profile',
      data: { location: 'ephemeral runner default profile', initiallyAbsent: true },
    },
    {
      step: 'installed',
      data: {
        exit: 0,
        version: originVersion,
        dir: WIN_INSTALL_DIR,
      },
    },
    { step: 'seeded', data: { marker: 'seed' } },
    {
      step: 'installer-started',
      data: {
        path: `C:\\Users\\runner\\AppData\\Local\\seuoffice-updater\\pending\\${installerName}`,
        seconds: 1.2,
      },
    },
  ]
  if (fault === 'none') {
    steps.push(
      { step: 'installer-ended', data: { exit: 0, noticed: [], seconds: 4.5 } },
      {
        step: 'after-install',
        data: {
          installDir: WIN_INSTALL_DIR,
          version: expectedVersion,
          appStartedByInstaller: true,
          autoRestarted: true,
          previousAppRestored: false,
          uninstallKeyRestored: false,
        },
      },
      { step: 'checked', data: { version: expectedVersion } },
      {
        step: 'second-update-download',
        data: {
          blockMap: true,
          blockMapRequests: 1,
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
        data: {
          registered: true,
          runOnceRegistered: true,
          exit: 0,
          runOnceExitCode: 0,
          scriptLeft: false,
          previousLeft: false,
          previousAppRestored: true,
          uninstallKeyRestored: true,
        },
      },
      {
        step: 'after-install',
        data: {
          installDir: WIN_INSTALL_DIR,
          version: expectedVersion,
          appStartedByInstaller: false,
          autoRestarted: false,
          previousAppRestored: true,
          uninstallKeyRestored: true,
        },
      },
      { step: 'checked', data: { version: expectedVersion } },
    )
  } else if (fault === 'block-start') {
    steps.push(
      {
        step: 'start-blocked',
        data: { path: `${WIN_INSTALL_DIR}\\SeuOffice.exe`, version: VERSION, seconds: 1.3 },
      },
      { step: 'installer-ended', data: { exit: 3, noticed: [], seconds: 5.1 } },
      {
        step: 'after-install',
        data: {
          installDir: WIN_INSTALL_DIR,
          version: expectedVersion,
          appStartedByInstaller: true,
          autoRestarted: true,
          previousAppRestored: true,
          uninstallKeyRestored: true,
        },
      },
      { step: 'checked', data: { version: expectedVersion } },
    )
  } else if (fault === 'lock-file') {
    steps.push(
      {
        step: 'file-held',
        data: {
          path: `${WIN_INSTALL_DIR}\\chrome_100_percent.pak`,
        },
      },
      {
        step: 'installer-ended',
        data: { exit: 5, noticed: [LOCK_FILE_NOTICE], seconds: 2.4 },
      },
      {
        step: 'after-install',
        data: {
          installDir: WIN_INSTALL_DIR,
          version: expectedVersion,
          appStartedByInstaller: true,
          autoRestarted: true,
          previousAppRestored: true,
          uninstallKeyRestored: true,
        },
      },
      { step: 'checked', data: { version: expectedVersion } },
    )
  }
  return steps
}

interface FixtureOptions {
  coBundledNext?: boolean
  candidateWorkflow?: string
  nextWorkflow?: string
  g6Workflow?: string
  g6Branch?: string
  candidateBranch?: string
  nextBranch?: string
  g6HeadSha?: string
  candidateHeadSha?: string
  nextHeadSha?: string
  g6HeadRepo?: string
  candidateHeadRepo?: string
  nextHeadRepo?: string
  g6Status?: string
  g6Conclusion?: string
  candidateConclusion?: string
  nextConclusion?: string
  g6Artifacts?: Array<{ name: string; expired: boolean }>
  candidateArtifacts?: Array<{ name: string; expired: boolean }>
  nextArtifacts?: Array<{ name: string; expired: boolean }>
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
  const candidateWorkflow = options.candidateWorkflow ?? '.github/workflows/seuoffice-shell.yml'
  const candidateBranch = options.candidateBranch ?? 'main'
  const g6Branch = options.g6Branch ?? 'main'
  const nextWorkflow = coBundled
    ? candidateWorkflow
    : (options.nextWorkflow ?? '.github/workflows/seuoffice-shell.yml')
  const nextBranch = coBundled ? candidateBranch : (options.nextBranch ?? 'main')
  const candidateDefSha = options.candidateHeadSha ?? TRUSTED_SHA
  const g6DefSha = options.g6HeadSha ?? TRUSTED_SHA
  const nextDefSha = coBundled ? candidateDefSha : (options.nextHeadSha ?? TRUSTED_SHA)
  const nextRunId = coBundled ? CANDIDATE_RUN : NEXT_RUN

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

  const validCandidateBranch = ['main', 'integration/tauri-first-candidate'].includes(
    candidateBranch,
  )
    ? candidateBranch
    : 'main'
  const validNextBranch = ['main', 'integration/tauri-first-candidate'].includes(nextBranch)
    ? nextBranch
    : 'main'
  const validCandidateWorkflow = [
    '.github/workflows/seuoffice-shell.yml',
    '.github/workflows/seuoffice-desktop.yml',
  ].includes(candidateWorkflow)
    ? candidateWorkflow
    : '.github/workflows/seuoffice-shell.yml'
  const validNextWorkflow = [
    '.github/workflows/seuoffice-shell.yml',
    '.github/workflows/seuoffice-desktop.yml',
  ].includes(nextWorkflow)
    ? nextWorkflow
    : '.github/workflows/seuoffice-shell.yml'

  const makeToReceipt = (
    platform: 'win32' | 'darwin',
    channel: 'latest' | 'stable',
    channels: ChannelEntry[],
  ) => ({
    runId: CANDIDATE_RUN,
    repository: REPO,
    workflow: validCandidateWorkflow,
    branch: validCandidateBranch,
    definitionSha: TRUSTED_SHA,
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
    repository: REPO,
    workflow: validNextWorkflow,
    branch: validNextBranch,
    definitionSha: TRUSTED_SHA,
    sourceSha: TRUSTED_SHA,
    platform,
    arch: platform === 'win32' ? 'x64' : 'arm64',
    version: NEXT_VERSION,
    channel,
    artifact: platform === 'win32' ? 'rust-bundle-win' : 'rust-bundle-mac',
    channels,
  })

  const makeYmlEvidence = (
    platform: 'win32' | 'darwin',
    channel: 'latest' | 'stable',
    ver: string,
    channels: ChannelEntry[],
  ) => {
    const feedName = `${channel}${platform === 'darwin' ? '-mac' : ''}.yml`
    const entry = channels
      .find((c) => c.channel === channel)!
      .files.find((f) => f.kind === 'feed' && f.name === feedName)!
    return {
      verified: true,
      file: entry.name,
      url: `https://github.com/${REPO}/releases/download/v${ver}/${entry.name}`,
      bytes: entry.bytes,
      sha256: entry.sha256,
      requests: 1,
    }
  }

  for (const origin of ORIGINS) {
    for (const channel of ['latest', 'stable'] as const) {
      const macDir = join(storeResults, `migration-unmodified-mac-${origin}-${channel}`)
      mkdirSync(macDir, { recursive: true })
      writeFileSync(
        join(macDir, 'result.json'),
        `${JSON.stringify(
          {
            from: origin,
            to: VERSION,
            next: NEXT_VERSION,
            channel,
            passed: true,
            feedRewritten: false,
            resigned: false,
            originalChannelYmlUsed: true,
            channelYmlEvidence: {
              to: makeYmlEvidence('darwin', channel, VERSION, macTarget.channels),
              next: makeYmlEvidence('darwin', channel, NEXT_VERSION, macNext.channels),
            },
            unmodifiedCandidate: true,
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
        const winDir = join(
          storeResults,
          `migration-unmodified-windows-${origin}-${channel}-${fault}`,
        )
        mkdirSync(winDir, { recursive: true })
        writeFileSync(
          join(winDir, 'result.json'),
          `${JSON.stringify(
            {
              from: origin,
              to: VERSION,
              next: NEXT_VERSION,
              channel,
              fault,
              passed: true,
              feedRewritten: false,
              resigned: false,
              originalChannelYmlUsed: true,
              channelYmlEvidence: {
                to: makeYmlEvidence('win32', channel, VERSION, winTarget.channels),
                ...(fault === 'none'
                  ? { next: makeYmlEvidence('win32', channel, NEXT_VERSION, winNext.channels) }
                  : {}),
              },
              unmodifiedCandidate: true,
              steps: makeWinSteps(origin, fault, channel),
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

  const receiptPath = join(storeReceipt, 'rust-migration-receipt.json')
  const receipt = buildG6ReleaseReceipt({
    resultsDir: storeResults,
    outputPath: receiptPath,
    repository: REPO,
    ref: `refs/heads/${['main', 'integration/tauri-first-candidate'].includes(g6Branch) ? g6Branch : 'main'}`,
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
    definitionSha: TRUSTED_SHA,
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
  const nextArtifacts = options.nextArtifacts ?? [
    { name: 'rust-bundle-win', expired: false },
    { name: 'rust-bundle-mac', expired: false },
  ]

  const execGh = (args: string[]): string => {
    if (args[0] === 'api' && args[1] === `repos/${REPO}/actions/runs/${G6_RUN}`) {
      return JSON.stringify({
        id: Number(G6_RUN),
        repository: { full_name: REPO },
        head_repository: { full_name: options.g6HeadRepo ?? REPO },
        head_branch: g6Branch,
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
        head_branch: candidateBranch,
        path: candidateWorkflow,
        event: 'workflow_dispatch',
        status: 'completed',
        conclusion: options.candidateConclusion ?? 'success',
        head_sha: candidateDefSha,
      })
    }
    if (args[0] === 'api' && args[1] === `repos/${REPO}/actions/runs/${NEXT_RUN}`) {
      return JSON.stringify({
        id: Number(NEXT_RUN),
        repository: { full_name: REPO },
        head_repository: { full_name: options.nextHeadRepo ?? REPO },
        head_branch: nextBranch,
        path: nextWorkflow,
        event: 'workflow_dispatch',
        status: 'completed',
        conclusion: options.nextConclusion ?? 'success',
        head_sha: nextDefSha,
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
    if (
      args[0] === 'api' &&
      args.includes(`repos/${REPO}/actions/runs/${NEXT_RUN}/artifacts?per_page=100`)
    ) {
      return JSON.stringify([{ artifacts: nextArtifacts }])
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

describe('buildG6ReleaseReceipt (P0-1 unmodified candidate & promotable G6 receipt issuance)', () => {
  it('refuses to issue a receipt when feedRewritten, resigned, or missing original YML flags are present (P0-1)', () => {
    for (const [label, mutation] of [
      ['feedRewritten', { feedRewritten: true, unmodifiedCandidate: false }],
      ['resigned', { resigned: true, unmodifiedCandidate: false }],
      ['missingOriginalYml', { originalChannelYmlUsed: false, unmodifiedCandidate: false }],
      ['unmodifiedFalse', { unmodifiedCandidate: false }],
    ] as const) {
      const { storeResults } = createVerifiedFixture()
      const macPath = join(
        storeResults,
        `migration-unmodified-mac-${ORIGINS[0]}-latest`,
        'result.json',
      )
      const mac = JSON.parse(readFileSync(macPath, 'utf8'))
      Object.assign(mac, mutation)
      writeFileSync(macPath, `${JSON.stringify(mac, null, 2)}\n`)

      const out = join(makeTempDir(`seuoffice-mod-${label}-`), 'rust-migration-receipt.json')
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
      ).toThrow(/non-promotable modified\/rewritten\/resigned/)
      expect(existsSync(out)).toBe(false)
    }
  })

  it('refuses single-channel, unapproved branch, or mismatched nextSourceSha receipts', () => {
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
        nextSourceSha: UNTRUSTED_SHA,
        workflowRunId: G6_RUN,
        definitionSha: TRUSTED_SHA,
      }),
    ).toThrow(/must all match/)
    expect(existsSync(out)).toBe(false)
  })
})

describe('verifyTauriG6Candidate (P0-1, P0-2, P0-3 zero-rebuild G6-verified Tauri release gate)', () => {
  it('passes end-to-end with unmodified dual-channel + rollback PASS receipt and separate verified next_run', async () => {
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

  it('supports co-bundled candidate runs and preflight without downloading binary bundles', async () => {
    const coBundled = createVerifiedFixture({
      coBundledNext: true,
      candidateWorkflow: '.github/workflows/seuoffice-desktop.yml',
      candidateBranch: 'integration/tauri-first-candidate',
      g6Branch: 'integration/tauri-first-candidate',
    })
    const pub = await verifyTauriG6Candidate({
      repo: REPO,
      version: VERSION,
      sourceSha: TRUSTED_SHA,
      candidateRun: CANDIDATE_RUN,
      g6Run: G6_RUN,
      workDir: coBundled.workDir,
      output: coBundled.outputDir,
      execGh: coBundled.execGh,
    })
    expect(pub.mode).toBe('publish')
    if (pub.mode !== 'publish') throw new Error('expected publish summary')
    expect(pub.files).toHaveLength(14)
    expect(existsSync(join(coBundled.outputDir, `SeuOffice-Setup-${NEXT_VERSION}.exe`))).toBe(false)

    const pre = createVerifiedFixture()
    const preflight = await verifyTauriG6Candidate({
      repo: REPO,
      version: VERSION,
      expectedSha: TRUSTED_SHA,
      candidateRun: CANDIDATE_RUN,
      g6Run: G6_RUN,
      workDir: pre.workDir,
      preflight: true,
      execGh: pre.execGh,
    })
    expect(preflight.mode).toBe('preflight')
    expect(pre.downloads).toEqual([{ runId: G6_RUN, name: 'rust-migration-receipt' }])
  })

  it('rejects modified/localhost-rewritten/resigned results even if embedded in a v2 receipt (P0-1)', async () => {
    for (const mutation of [
      { feedRewritten: true },
      { resigned: true },
      { originalChannelYmlUsed: false },
      { unmodifiedCandidate: false },
    ]) {
      const fx = createVerifiedFixture({
        mutateReceipt: (receipt) => {
          const rows = receipt.results as Array<{ result: Record<string, unknown> }>
          Object.assign(rows[0].result, mutation)
        },
      })
      await expect(
        verifyTauriG6Candidate({
          repo: REPO,
          version: VERSION,
          expectedSha: TRUSTED_SHA,
          candidateRun: CANDIDATE_RUN,
          g6Run: G6_RUN,
          workDir: fx.workDir,
          output: fx.outputDir,
          execGh: fx.execGh,
        }),
      ).rejects.toThrow(/non-promotable modified\/rewritten\/resigned/)
    }
  })

  it('rejects originalChannelYmlUsed=true without HTTP-served GitHub URL and hash-matched channelYmlEvidence (P0-1)', async () => {
    for (const mutate of [
      (res: Record<string, unknown>) => {
        delete res.channelYmlEvidence
      },
      (res: Record<string, unknown>) => {
        const ev = res.channelYmlEvidence as { to: Record<string, unknown> }
        ev.to.url = 'http://127.0.0.1:8765/latest-mac.yml'
      },
      (res: Record<string, unknown>) => {
        const ev = res.channelYmlEvidence as { to: Record<string, unknown> }
        ev.to.sha256 = '0'.repeat(64)
      },
    ]) {
      const fx = createVerifiedFixture({
        mutateReceipt: (receipt) => {
          const rows = receipt.results as Array<{ result: Record<string, unknown> }>
          mutate(rows[0].result)
        },
      })
      await expect(
        verifyTauriG6Candidate({
          repo: REPO,
          version: VERSION,
          expectedSha: TRUSTED_SHA,
          candidateRun: CANDIDATE_RUN,
          g6Run: G6_RUN,
          workDir: fx.workDir,
          output: fx.outputDir,
          execGh: fx.execGh,
        }),
      ).rejects.toThrow(/HTTP-served original channel YML evidence/)
    }
  })

  type WinStep = { step: string; data?: Record<string, unknown> }
  type WinResult = Record<string, unknown> & { steps: WinStep[] }

  async function expectWinResultRejected(
    fault: 'none' | 'kill-installer' | 'block-start' | 'lock-file',
    mutate: (result: WinResult) => void,
    pattern: RegExp,
  ) {
    const fx = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        const rows = receipt.results as Array<{
          platform: string
          fault?: string
          result: WinResult
        }>
        mutate(rows.find((r) => r.platform === 'win32' && r.fault === fault)!.result)
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: fx.workDir,
        output: fx.outputDir,
        execGh: fx.execGh,
      }),
    ).rejects.toThrow(pattern)
  }

  function winStep(result: WinResult, name: string): WinStep {
    return result.steps.find((s) => s.step === name)!
  }

  function moveStep(result: WinResult, name: string, after: string) {
    const step = winStep(result, name)
    result.steps = result.steps.filter((s) => s !== step)
    result.steps.splice(result.steps.indexOf(winStep(result, after)) + 1, 0, step)
  }

  it('rejects block-start without the staged candidate exe execution-deny evidence', async () => {
    const otherDir = 'C:\\Users\\runner\\AppData\\Local\\Programs\\Other'
    for (const mutate of [
      (r: WinResult) => {
        r.steps = r.steps.filter((s) => s.step !== 'start-blocked')
      },
      (r: WinResult) => {
        const blocked = winStep(r, 'start-blocked')
        r.steps.splice(r.steps.indexOf(blocked), 0, { ...blocked, data: { ...blocked.data } })
      },
      (r: WinResult) => {
        winStep(r, 'start-blocked').data!.path = `${otherDir}\\SeuOffice.exe`
      },
      (r: WinResult) => {
        winStep(r, 'start-blocked').data!.path = `${WIN_INSTALL_DIR}\\Uninstall SeuOffice.exe`
      },
      (r: WinResult) => {
        winStep(r, 'start-blocked').data!.path = 'SeuOffice.exe'
      },
      (r: WinResult) => {
        winStep(r, 'start-blocked').data!.version = ORIGINS[0].slice(1)
      },
      (r: WinResult) => {
        delete winStep(r, 'start-blocked').data!.version
      },
      (r: WinResult) => {
        winStep(r, 'start-blocked').data!.seconds = -1
      },
      (r: WinResult) => {
        delete winStep(r, 'start-blocked').data!.seconds
      },
      // The block must land while the candidate installer runs.
      (r: WinResult) => moveStep(r, 'start-blocked', 'seeded'),
      (r: WinResult) => moveStep(r, 'start-blocked', 'installer-ended'),
      (r: WinResult) => {
        delete winStep(r, 'installed').data!.dir
      },
      (r: WinResult) => {
        winStep(r, 'installed').data!.dir = 'Programs\\SeuOffice'
      },
      // The rollback must be read back from the folder that was blocked.
      (r: WinResult) => {
        winStep(r, 'after-install').data!.installDir = otherDir
      },
    ]) {
      await expectWinResultRejected(
        'block-start',
        mutate,
        /staged candidate exe execution-deny block-start evidence/,
      )
    }
  })

  it('rejects block-start evidence from the retired IFEO harness', async () => {
    await expectWinResultRejected(
      'block-start',
      (r) => {
        r.steps.push({
          step: 'ifeo-blocked',
          data: { intercepted: true, target: `${WIN_INSTALL_DIR}\\SeuOffice.exe` },
        })
      },
      /retired IFEO block-start evidence/,
    )
  })

  it('rejects a block-start rollback that did not restart the previous app or restore its Uninstall key', async () => {
    for (const field of [
      'autoRestarted',
      'appStartedByInstaller',
      'previousAppRestored',
      'uninstallKeyRestored',
    ]) {
      await expectWinResultRejected(
        'block-start',
        (r) => {
          winStep(r, 'after-install').data![field] = false
        },
        /incomplete block-start rollback or auto-restart/,
      )
    }
  })

  it('rejects a Windows run whose started installer is not the candidate installer of its channel', async () => {
    const pending = 'C:\\Users\\runner\\AppData\\Local\\seuoffice-updater\\pending'
    for (const path of [
      `${pending}\\SeuOffice-Setup-${NEXT_VERSION}.exe`,
      `${pending}\\SeuOffice-Setup-${VERSION}-stable.exe`,
      `C:\\temp\\SeuOffice-Setup-${VERSION}.exe`,
      undefined,
    ]) {
      await expectWinResultRejected(
        'block-start',
        (r) => {
          winStep(r, 'installer-started').data!.path = path
        },
        /candidate update installer/,
      )
    }
  })

  it('rejects lock-file without exit 5 and the unanswered installed-version-stays notice', async () => {
    for (const mutate of [
      (r: WinResult) => {
        winStep(r, 'installer-ended').data!.noticed = []
      },
      (r: WinResult) => {
        delete winStep(r, 'installer-ended').data!.noticed
      },
      (r: WinResult) => {
        winStep(r, 'installer-ended').data!.noticed = ['SeuOffice Setup : Installing']
      },
      // Nobody may answer the installer in an update.
      (r: WinResult) => {
        winStep(r, 'installer-ended').data!.answered = ['OK']
      },
      (r: WinResult) => {
        winStep(r, 'installer-ended').data!.exit = 0
      },
    ]) {
      await expectWinResultRejected('lock-file', mutate, /lock-file exit 5/)
    }
    await expectWinResultRejected(
      'lock-file',
      (r) => {
        winStep(r, 'file-held').data!.path = 'C:\\Users\\runner\\elsewhere\\file.pak'
      },
      /file-held evidence/,
    )
  })

  it('rejects a Windows result that reports cleanup errors', async () => {
    await expectWinResultRejected(
      'block-start',
      (r) => {
        r.cleanupErrors = ['RestoreStartBlock: access denied']
      },
      /cleanup errors/,
    )
  })

  it('rejects unregistered RunOnce kill-installer, exit 0 / failed autoRestart block-start, and disk-only blockMap (P0-2)', async () => {
    // 1. kill-installer without RunOnce registered
    const unregisteredKill = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        const rows = receipt.results as Array<{
          platform: string
          fault?: string
          result: { steps?: Array<{ step: string; data?: Record<string, unknown> }> }
        }>
        const killRow = rows.find((r) => r.platform === 'win32' && r.fault === 'kill-installer')!
        const recovery = killRow.result.steps!.find((s) => s.step === 'sign-in-recovery')!
        recovery.data = {
          registered: false,
          runOnceRegistered: false,
          runOnceExitCode: null,
          scriptLeft: false,
          previousLeft: false,
          previousAppRestored: true,
          uninstallKeyRestored: true,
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
        workDir: unregisteredKill.workDir,
        output: unregisteredKill.outputDir,
        execGh: unregisteredKill.execGh,
      }),
    ).rejects.toThrow(/kill-installer RunOnce rollback/)

    // 2. block-start with exit code 0 (instead of 3)
    const blockStartExit0 = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        const rows = receipt.results as Array<{
          platform: string
          fault?: string
          result: { steps?: Array<{ step: string; data?: Record<string, unknown> }> }
        }>
        const row = rows.find((r) => r.platform === 'win32' && r.fault === 'block-start')!
        row.result.steps!.find((s) => s.step === 'installer-ended')!.data!.exit = 0
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: blockStartExit0.workDir,
        output: blockStartExit0.outputDir,
        execGh: blockStartExit0.execGh,
      }),
    ).rejects.toThrow(/block-start rollback requires installer exit code 3/)

    // 3. block-start with autoRestarted === false
    const blockStartNoRestart = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        const rows = receipt.results as Array<{
          platform: string
          fault?: string
          result: { steps?: Array<{ step: string; data?: Record<string, unknown> }> }
        }>
        const row = rows.find((r) => r.platform === 'win32' && r.fault === 'block-start')!
        row.result.steps!.find((s) => s.step === 'after-install')!.data!.autoRestarted = false
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: blockStartNoRestart.workDir,
        output: blockStartNoRestart.outputDir,
        execGh: blockStartNoRestart.execGh,
      }),
    ).rejects.toThrow(/incomplete block-start rollback or auto-restart/)

    // 4. blockMap: true (file existed on disk) but blockMapRequests: 0 (no HTTP server request!)
    const diskOnlyBlockMap = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        const rows = receipt.results as Array<{
          platform: string
          fault?: string
          result: { steps?: Array<{ step: string; data?: Record<string, unknown> }> }
        }>
        const normalRow = rows.find((r) => r.platform === 'win32' && r.fault === 'none')!
        normalRow.result.steps!.find((s) => s.step === 'second-update-download')!.data = {
          blockMap: true,
          blockMapRequests: 0,
          wholeFile: false,
          rangeRequests: 4,
          rangeBytes: 12000,
          installerBytes: 500000,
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
        workDir: diskOnlyBlockMap.workDir,
        output: diskOnlyBlockMap.outputDir,
        execGh: diskOnlyBlockMap.execGh,
      }),
    ).rejects.toThrow(/server-verified differential blockmap download evidence/)
  })

  it('rejects unapproved next_run provenance (branch, workflow, SHA, or fork repo) via API and receipt (P0-3)', async () => {
    const badNextSha = createVerifiedFixture({ nextHeadSha: UNTRUSTED_SHA })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: badNextSha.workDir,
        output: badNextSha.outputDir,
        execGh: badNextSha.execGh,
      }),
    ).rejects.toThrow(/next_run 90003 does not match/)

    const badNextBranch = createVerifiedFixture({ nextBranch: 'feat/unapproved-next' })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: badNextBranch.workDir,
        output: badNextBranch.outputDir,
        execGh: badNextBranch.execGh,
      }),
    ).rejects.toThrow(/next_run 90003 does not match/)

    const badNextWorkflow = createVerifiedFixture({
      nextWorkflow: '.github/workflows/seuoffice-migration.yml',
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: badNextWorkflow.workDir,
        output: badNextWorkflow.outputDir,
        execGh: badNextWorkflow.execGh,
      }),
    ).rejects.toThrow(/next_run 90003 does not match/)

    const badNextFork = createVerifiedFixture({ nextHeadRepo: 'attacker/seuoffice' })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: badNextFork.workDir,
        output: badNextFork.outputDir,
        execGh: badNextFork.execGh,
      }),
    ).rejects.toThrow(/next_run 90003 does not match/)

    const forgedNextReceiptSha = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        ;(receipt.next as Record<string, unknown>).sourceSha = UNTRUSTED_SHA
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: forgedNextReceiptSha.workDir,
        output: forgedNextReceiptSha.outputDir,
        execGh: forgedNextReceiptSha.execGh,
      }),
    ).rejects.toThrow(/invalid next candidate identity or provenance/)
  })

  it('rejects non-PASS statuses, untrusted g6/candidate SHA or branch, loopback artifacts, and tampered bytes', async () => {
    const failedG6 = createVerifiedFixture({
      mutateReceipt: (receipt) => {
        receipt.g6 = 'FAILED'
      },
    })
    await expect(
      verifyTauriG6Candidate({
        repo: REPO,
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: failedG6.workDir,
        output: failedG6.outputDir,
        execGh: failedG6.execGh,
      }),
    ).rejects.toThrow(/did not explicitly PASS/)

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

    const badRepo = createVerifiedFixture()
    await expect(
      verifyTauriG6Candidate({
        repo: 'seuput-inc/seuoffice-tauri-releases',
        version: VERSION,
        expectedSha: TRUSTED_SHA,
        candidateRun: CANDIDATE_RUN,
        g6Run: G6_RUN,
        workDir: badRepo.workDir,
        output: badRepo.outputDir,
        execGh: badRepo.execGh,
      }),
    ).rejects.toThrow(/release repository must be seuput-inc\/seuoffice/)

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

describe('driver metadata flags, HTTP blockmap logging, and workflow/doc contracts', () => {
  const macRunner = readFileSync(join(ROOT, 'tools/migration-test/mac-runner.sh'), 'utf8')
  const winDesktop = readFileSync(join(ROOT, 'tools/migration-test/win-desktop.ps1'), 'utf8')
  const migrationWorkflow = readFileSync(
    join(ROOT, '.github/workflows/seuoffice-migration.yml'),
    'utf8',
  )
  const releaseDoc = readFileSync(join(ROOT, 'docs/seuoffice/판-내기.md'), 'utf8')

  it('records feedRewritten/resigned/unmodifiedCandidate flags, staged-exe execution-deny block-start evidence, dual-channel origins, WKWebView AX UI, and GET-only completed blockmap logging', () => {
    const feedScript = readFileSync(join(ROOT, 'tools/migration-test/feed.mjs'), 'utf8')
    expect(macRunner).toContain('unmodified_mode=${UNMODIFIED_CANDIDATE:-false}')
    expect(macRunner).toContain('feed_rewritten=true')
    expect(macRunner).toContain('resigned=true')
    expect(macRunner).toContain('unmodifiedCandidate')
    expect(macRunner).toContain('channelYmlEvidence')
    expect(macRunner).toContain('verify-yml-log')
    // P0-1: Support both latest and stable origin archives (no blanket stable exclusion).
    expect(macRunner).not.toContain('grep -v stable')
    expect(macRunner).toContain('SeuOffice-*-arm64-mac-stable.zip')
    expect(winDesktop).not.toContain("Where-Object { $_.Name -notmatch 'stable' }")
    expect(winDesktop).toContain('SeuOffice-Setup-*-stable.exe')
    // P0-1: Replace Chromium CDP calls against Tauri WKWebView with native macOS AX UI control.
    expect(macRunner).not.toContain('probe check')
    expect(macRunner).toContain('mac_ui_check')
    expect(macRunner).toContain('mac_ui_update')
    expect(macRunner).toContain('AXUIElementCreateApplication')
    expect(macRunner).toContain('start_candidate_app')
    // P0-1: Isolated GitHub HTTPS proxy for unmodified candidates.
    expect(macRunner).toContain('feed.mjs" proxy')
    expect(winDesktop).toContain("'proxy'")
    expect(winDesktop).toContain('verify-yml-log')
    expect(winDesktop).toContain('channelYmlEvidence')
    expect(winDesktop).toContain('[switch]$NoFeedRewrite')
    expect(winDesktop).toContain('$script:result.feedRewritten = $true')
    expect(winDesktop).toContain('unmodifiedCandidate')
    expect(winDesktop).toContain('runOnceRegistered')
    expect(winDesktop).toContain('runOnceExitCode')
    expect(winDesktop).toContain('autoRestarted')
    expect(winDesktop).toContain('uninstallKeyRestored')
    expect(winDesktop).toContain('blockMapRequests')
    expect(winDesktop).not.toContain('blockMap = Test-Path "$Next.blockmap"')
    // block-start denies running the staged candidate exe and records the
    // start-blocked evidence the release verifier requires, then takes the
    // deny ACE away before the rollback is read back.
    expect(winDesktop).not.toContain('function RestoreIfeo')
    expect(winDesktop).not.toContain("Step 'ifeo-blocked'")
    expect(winDesktop).not.toContain('Start-Sleep 15')
    expect(winDesktop).toContain(
      "Step 'start-blocked' @{ path = $blockedExe; version = $ToVersion; seconds = $t.Elapsed.TotalSeconds }",
    )
    const blockStartIdx = winDesktop.indexOf("elseif ($Fault -eq 'block-start' -and $installer)")
    const afterInstallWaitIdx = winDesktop.indexOf(
      'for ($i = 0; $i -lt 90 -and -not (AppProcesses); $i++)',
    )
    const releaseBeforeWaitIdx = winDesktop.lastIndexOf('RestoreStartBlock', afterInstallWaitIdx)
    expect(blockStartIdx).toBeGreaterThan(-1)
    expect(releaseBeforeWaitIdx).toBeGreaterThan(blockStartIdx)
    expect(winDesktop).toContain("Step 'after-install' @{")
    expect(winDesktop).toContain('installDir = (InstallDir)')
    // lock-file answers nothing and records the notice the verifier requires.
    expect(winDesktop).toContain("'The installed version stays.'")
    // P1-2: Exclude HEAD and aborted GET responses from completed byte accounting.
    expect(winDesktop).toContain("'^GET\\s+'")
    expect(winDesktop).not.toContain('(GET|HEAD)')
    expect(feedScript).toContain("res.on('finish'")
    expect(feedScript).toContain('res.writableEnded')
    expect(feedScript).toContain('CHANNEL_YML_SERVED')
    // P0-1: Legacy SeuPut0705/seuoffice -> 301 redirect to canonical seuput-inc/seuoffice.
    expect(feedScript).toContain('seuput0705')
    expect(feedScript).toContain('PROXY_REDIRECT')
    // P0-3: Synchronize seed.json aiKey with g6-profile.mjs fixture key so rollback checks match.
    expect(winDesktop).toContain('$seedData.aiKey = [string]$fixtureData.aiKey.plain')
    // P1-2: Keep temporary TLS keys & macOS keychain passwords outside artifact upload dirs.
    expect(winDesktop).toContain('g6-secrets-$PID')
    expect(winDesktop).not.toContain("Join-Path $Out 'proxy-tls'")
    expect(macRunner).toContain('secrets_dir="$RUNNER_TEMP/g6-secrets-$$"')
    expect(macRunner).not.toContain('$out/proxy-tls')
    expect(macRunner).not.toContain('$out/g6-keychain.pw')
    expect(migrationWorkflow).toContain('id: verify-no-secrets')
    expect(migrationWorkflow).toContain("steps.verify-no-secrets.outcome == 'success'")
    expect(migrationWorkflow).toContain("-Channel '${{ matrix.channel }}'")
    expect(migrationWorkflow).toContain('CHANNEL: ${{ matrix.channel }}')
  })

  it('separates modified-install baseline from unmodified real-UI release-receipt and pins GITHUB_SHA in resolve', () => {
    expect(migrationWorkflow).toContain('to_source_sha and next_source_sha must match')
    expect(migrationWorkflow).toContain('must match workflow commit GITHUB_SHA')
    expect(migrationWorkflow).toContain('unmodified_candidate:')
    expect(migrationWorkflow).toContain('  baseline-evidence:')
    expect(migrationWorkflow).toContain('  unmodified-windows:')
    expect(migrationWorkflow).toContain('  unmodified-mac:')
    const receiptJob = migrationWorkflow.slice(migrationWorkflow.indexOf('  release-receipt:'))
    expect(receiptJob).toContain('needs: [resolve, unmodified-windows, unmodified-mac]')
    expect(receiptJob).not.toContain('needs: [resolve, windows, mac]')
    expect(receiptJob).toContain('pattern: migration-unmodified-*')
    expect(receiptJob).toContain('ARTIFACT_PREFIX: migration-unmodified')
    expect(receiptJob).toContain('node scripts/build-g6-release-receipt.mjs')
    expect(releaseDoc).toContain('feedRewritten: false')
    expect(releaseDoc).toContain('unmodifiedCandidate: true')
    expect(releaseDoc).toContain('block-start')
    expect(releaseDoc).toContain('to_run')
    expect(releaseDoc).toContain('next_run')
  })
})
