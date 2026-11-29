// Seeds and verifies stage 3 migration §1 data (settings, AI key, project chat,
// crash-recovery copy, and Tauri localStorage import cache) without CDP or
// mock-keychain overrides.
import { createHash, randomUUID } from 'node:crypto'
import {
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from 'node:fs'
import { basename, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'

const PROJECT_ID = 'g6-mig-proj'
const PROJECT_NAME = 'G6 Migration Project'
const CHAT_ID = 'g6-mig-chat'
const CHAT_TITLE = 'G6 Migration Chat'
const INSTALL_ID = 'g6-install'
const RECOVERY_ID = 'g6-mig-rec'
const RECOVERY_TITLE = 'G6 Migration Recovery'

function sha256File(path) {
  const info = lstatSync(path)
  if (!info.isFile()) throw Error(`Expected a regular file: ${path}`)
  return createHash('sha256').update(readFileSync(path)).digest('hex')
}

function readJsonObject(path) {
  if (!existsSync(path)) return {}
  const parsed = JSON.parse(readFileSync(path, 'utf8'))
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw Error(`Expected a JSON object in ${path}`)
  }
  return parsed
}

function samePath(a, b) {
  const norm = (p) => resolve(p).replace(/[\\/]+$/, '')
  return process.platform === 'win32'
    ? norm(a).toLowerCase() === norm(b).toLowerCase()
    : norm(a) === norm(b)
}

export function seedProfile({ profileDir, projectDir, docPath }) {
  const profile = resolve(profileDir)
  const project = resolve(projectDir)
  const doc = resolve(docPath)
  const now = new Date().toISOString()
  const token = randomUUID()
  const aiKey = `sk-g6-migration-${token}`
  const chatMarker = `G6-PROJECT-CHAT-${token}`

  mkdirSync(profile, { recursive: true })
  const projectDataDir = join(project, '.seuoffice')
  const chatsDir = join(projectDataDir, 'chats')
  mkdirSync(chatsDir, { recursive: true })

  const projectFile = join(projectDataDir, 'project.json')
  writeFileSync(
    projectFile,
    `${JSON.stringify({ version: 1, id: PROJECT_ID, name: PROJECT_NAME, createdAt: now }, null, 2)}\n`,
  )
  const chatInfoFile = join(chatsDir, `${CHAT_ID}.json`)
  writeFileSync(
    chatInfoFile,
    `${JSON.stringify(
      {
        version: 1,
        id: CHAT_ID,
        projectId: PROJECT_ID,
        title: CHAT_TITLE,
        createdAt: now,
        updatedAt: now,
        origin: INSTALL_ID,
        lastEditor: 'home',
        documents: [],
      },
      null,
      2,
    )}\n`,
  )
  const chatLogFile = join(chatsDir, `${CHAT_ID}.jsonl`)
  const messages = [
    {
      id: `m1-${token}`,
      role: 'user',
      content: `Migration check ${chatMarker}`,
      createdAt: now,
      editor: 'home',
      origin: INSTALL_ID,
    },
    {
      id: `m2-${token}`,
      role: 'assistant',
      content: `Preserved ${chatMarker}`,
      createdAt: now,
      editor: 'home',
      origin: INSTALL_ID,
    },
  ]
  writeFileSync(chatLogFile, `${messages.map((m) => JSON.stringify(m)).join('\n')}\n`)

  const settingsPath = join(profile, 'app-settings.json')
  const settings = readJsonObject(settingsPath)
  const existingProjects =
    settings.projects && typeof settings.projects === 'object' && !Array.isArray(settings.projects)
      ? settings.projects
      : {}
  const list = Array.isArray(existingProjects.list)
    ? existingProjects.list.filter((entry) => entry?.id !== PROJECT_ID)
    : []
  list.unshift({ id: PROJECT_ID, path: project, pinned: false, lastUsedAt: now })
  const mergedSettings = {
    ...settings,
    theme: 'dark',
    autoUpdateCheck: true,
    projects: {
      installId: existingProjects.installId || INSTALL_ID,
      list,
      trust: {
        ...(existingProjects.trust || {}),
        [PROJECT_ID]: { decision: 'use', hashes: {} },
      },
      outsideDocuments: existingProjects.outsideDocuments || {},
      optedOutDocuments: existingProjects.optedOutDocuments || {},
      settings: {
        ...(existingProjects.settings || {}),
        [PROJECT_ID]: { memoryEnabled: true, readAgentsFiles: false },
      },
    },
  }
  writeFileSync(settingsPath, `${JSON.stringify(mergedSettings, null, 2)}\n`)

  const aiSettingsPath = join(profile, 'ai-settings.json')
  const aiSettings = readJsonObject(aiSettingsPath)
  const existingProviders =
    aiSettings.providers &&
    typeof aiSettings.providers === 'object' &&
    !Array.isArray(aiSettings.providers)
      ? aiSettings.providers
      : {}
  const mergedAiSettings = {
    ...aiSettings,
    provider: 'openai',
    providers: {
      ...existingProviders,
      openai: {
        ...(existingProviders.openai || {}),
        apiKey: aiKey,
        model: existingProviders.openai?.model || 'gpt-4o-mini',
      },
    },
  }
  writeFileSync(aiSettingsPath, `${JSON.stringify(mergedAiSettings, null, 2)}\n`)

  const recoveryDir = join(profile, 'docs-autosave', 'untitled')
  mkdirSync(recoveryDir, { recursive: true })
  const recoveryDocPath = join(recoveryDir, `${RECOVERY_ID}.docx`)
  copyFileSync(doc, recoveryDocPath)
  const recoveryMetaPath = `${recoveryDocPath}.meta.json`
  writeFileSync(
    recoveryMetaPath,
    `${JSON.stringify(
      {
        version: 1,
        kind: 'docs',
        filePath: null,
        untitledId: RECOVERY_ID,
        title: RECOVERY_TITLE,
        writtenAt: Date.now(),
        runId: 'g6-bridge-seed',
        state: 'undecided',
      },
      null,
      2,
    )}\n`,
  )

  return {
    schema: 'seuoffice-g6-profile-fixture/v1',
    settings: { theme: 'dark', autoUpdateCheck: true },
    aiKey: { provider: 'openai', plain: aiKey },
    project: {
      id: PROJECT_ID,
      name: PROJECT_NAME,
      path: project,
      chatId: CHAT_ID,
      marker: chatMarker,
      projectFileSha256: sha256File(projectFile),
      chatInfoSha256: sha256File(chatInfoFile),
      chatLogSha256: sha256File(chatLogFile),
    },
    recovery: {
      id: RECOVERY_ID,
      title: RECOVERY_TITLE,
      fileName: basename(recoveryDocPath),
      docSha256: sha256File(recoveryDocPath),
    },
  }
}

export function verifyProfile({ profileDir, fixture, skipLocalStorageImport = false }) {
  const profile = resolve(profileDir)

  // 1. Settings + project registry
  const settingsPath = join(profile, 'app-settings.json')
  if (!existsSync(settingsPath)) throw Error('app-settings.json is missing after update')
  const settings = readJsonObject(settingsPath)
  if (
    settings.theme !== fixture.settings.theme ||
    settings.autoUpdateCheck !== fixture.settings.autoUpdateCheck
  ) {
    throw Error('app-settings.json did not preserve seeded theme/autoUpdateCheck settings')
  }
  const projectList = settings.projects?.list
  if (
    !Array.isArray(projectList) ||
    !projectList.some(
      (entry) => entry?.id === fixture.project.id && samePath(entry.path, fixture.project.path),
    )
  ) {
    throw Error('app-settings.json lost the registered G6 project entry')
  }

  // 2. Project folder and project chat files
  const projectDataDir = join(fixture.project.path, '.seuoffice')
  const projectFile = join(projectDataDir, 'project.json')
  const chatInfoFile = join(projectDataDir, 'chats', `${fixture.project.chatId}.json`)
  const chatLogFile = join(projectDataDir, 'chats', `${fixture.project.chatId}.jsonl`)
  if (sha256File(projectFile) !== fixture.project.projectFileSha256) {
    throw Error('project.json changed during migration')
  }
  if (sha256File(chatInfoFile) !== fixture.project.chatInfoSha256) {
    throw Error('project chat metadata changed during migration')
  }
  if (sha256File(chatLogFile) !== fixture.project.chatLogSha256) {
    throw Error('project chat transcript changed during migration')
  }
  if (!readFileSync(chatLogFile, 'utf8').includes(fixture.project.marker)) {
    throw Error('project chat marker is missing from transcript')
  }

  // 3. AI key (plain on macOS ad-hoc / unsealed, or OS-sealed `enc:` on Windows DPAPI)
  const aiSettingsPath = join(profile, 'ai-settings.json')
  if (!existsSync(aiSettingsPath)) throw Error('ai-settings.json is missing after update')
  const ai = readJsonObject(aiSettingsPath)
  const storedKey = ai.providers?.[fixture.aiKey.provider]?.apiKey
  const keyValid =
    storedKey === fixture.aiKey.plain ||
    (typeof storedKey === 'string' && storedKey.startsWith('enc:') && storedKey.length > 8)
  if (!keyValid) {
    throw Error('ai-settings.json lost or corrupted the seeded AI key')
  }

  // 4. Crash-recovery copy and metadata
  const recoveryDocPath = join(profile, 'docs-autosave', 'untitled', fixture.recovery.fileName)
  const recoveryMetaPath = `${recoveryDocPath}.meta.json`
  if (!existsSync(recoveryDocPath) || !existsSync(recoveryMetaPath)) {
    throw Error('crash-recovery copy or metadata is missing after update')
  }
  if (sha256File(recoveryDocPath) !== fixture.recovery.docSha256) {
    throw Error('crash-recovery copy bytes changed during migration')
  }
  const meta = readJsonObject(recoveryMetaPath)
  if (
    meta.kind !== 'docs' ||
    meta.untitledId !== fixture.recovery.id ||
    meta.title !== fixture.recovery.title ||
    !['undecided', 'later'].includes(meta.state)
  ) {
    throw Error(`unexpected crash-recovery metadata state: ${JSON.stringify(meta)}`)
  }

  // 5. Tauri localStorage import cache
  let localStorageImport = false
  if (!skipLocalStorageImport) {
    const lsImportPath = join(profile, 'localstorage-import-v1.json')
    if (!existsSync(lsImportPath) || !lstatSync(lsImportPath).isFile()) {
      throw Error('localstorage-import-v1.json is missing after Tauri startup')
    }
    const ls = readJsonObject(lsImportPath)
    if (
      ls.version !== 1 ||
      !ls.origins ||
      typeof ls.origins !== 'object' ||
      Array.isArray(ls.origins)
    ) {
      throw Error('localstorage-import-v1.json has an invalid schema')
    }
    localStorageImport = true
  }

  return {
    settings: true,
    aiKey: true,
    projectChat: true,
    recovery: true,
    localStorageImport,
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const [command, ...rest] = process.argv.slice(2)
  const { values } = parseArgs({
    args: rest,
    options: {
      profile: { type: 'string' },
      project: { type: 'string' },
      doc: { type: 'string' },
      out: { type: 'string' },
      fixture: { type: 'string' },
      'skip-localstorage-import': { type: 'boolean', default: false },
    },
  })
  if (command === 'seed') {
    if (!values.profile || !values.project || !values.doc || !values.out) {
      throw Error(
        'usage: g6-profile.mjs seed --profile <dir> --project <dir> --doc <file> --out <json>',
      )
    }
    const fixture = seedProfile({
      profileDir: values.profile,
      projectDir: values.project,
      docPath: values.doc,
    })
    writeFileSync(values.out, `${JSON.stringify(fixture, null, 2)}\n`)
    console.log(JSON.stringify({ seeded: true, recoveryTitle: fixture.recovery.title }))
  } else if (command === 'verify') {
    if (!values.profile || !values.fixture) {
      throw Error(
        'usage: g6-profile.mjs verify --profile <dir> --fixture <json> [--skip-localstorage-import]',
      )
    }
    const fixture = JSON.parse(readFileSync(values.fixture, 'utf8'))
    const result = verifyProfile({
      profileDir: values.profile,
      fixture,
      skipLocalStorageImport: values['skip-localstorage-import'],
    })
    console.log(JSON.stringify(result))
  } else {
    throw Error('usage: g6-profile.mjs seed|verify ...')
  }
}
