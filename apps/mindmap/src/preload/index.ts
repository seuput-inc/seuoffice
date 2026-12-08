import type { AiPanelPrefs } from '@seuoffice/ui'
import { createPreloadHelpers, projectChatBridge } from '@seuoffice/electron-utils/preload-bridge'
import { contextBridge, ipcRenderer, webUtils } from 'electron'
import { driveAiBridge } from '@seuoffice/electron-utils/drive-ai-bridge'
import { mcpToolsBridge } from '@seuoffice/electron-utils/mcp-tools-bridge'
import { outboundBridge } from '@seuoffice/electron-utils/outbound-bridge'
import { userSkillsBridge } from '@seuoffice/electron-utils/user-skills-bridge'
import {
  PROJECT_FOLDER_BRIDGE_KEY,
  projectFolderBridge,
} from '@seuoffice/electron-utils/project-folder-bridge'
import { USER_SKILLS_BRIDGE_KEY } from '@seuoffice/electron-utils/user-skills-channels'
import { docAttachBridge } from '@seuoffice/electron-utils/doc-attach-bridge'
import { DOC_ATTACH_BRIDGE_KEY } from '@seuoffice/electron-utils/doc-attach-channels'
import { SPLIT_PANE_BRIDGE_KEY, splitPaneBridge } from '@seuoffice/electron-utils/split-pane-bridge'
import type { Lang } from '@seuoffice/i18n'
import type { AiStreamChunk } from '@seuoffice/ai-provider'
import { SUBSCRIPTION_IPC_CHANNELS } from '@seuoffice/ai-provider/browser'
import { installDropOpenBridge } from '@seuoffice/electron-utils/drop-open'
import { AI_CHANNELS, APP_CHANNELS, MINDMAP_CHANNELS } from '../shared/ipc'
import type {
  AutoSaveDefault,
  ExportFormat,
  MindmapAiApi,
  MindmapApi,
  MindmapCoreApi,
  MindmapExportApi,
  MindmapHandoffApi,
  MindmapMakeFromApi,
  MindmapMenuCommand,
  MindmapQueryApi,
  MindmapRecoveryApi,
  MindmapSeedApi,
  SaveMode,
  UiTheme,
} from '../shared/ipc'
import {
  SUBSCRIPTION_INSTALL_HELP_CHANNEL,
  subscriptionLaunchResultOf,
  subscriptionMeteredResultOf,
  subscriptionStatusMapOf,
} from '../shared/subscription-api'
import type { MindmapSubscriptionApi } from '../shared/subscription-api'

/** Subscribes to a channel the main process sends on; the handler call returns the way to stop. */
const { listen } = createPreloadHelpers(ipcRenderer)

// ---- the editor itself: open, save, links, menu commands, the shell's settings ----

const core: MindmapCoreApi = {
  consumePending: () => ipcRenderer.invoke(MINDMAP_CHANNELS.consumePending),
  openFile: (path) => ipcRenderer.invoke(MINDMAP_CHANNELS.openFile, path),
  recoveryInitialized: (token, ok, error) =>
    ipcRenderer.invoke(MINDMAP_CHANNELS.recoveryInitialized, token, ok, error),
  save: (request) => ipcRenderer.invoke(MINDMAP_CHANNELS.save, request),
  saveIntoProject: (request) => ipcRenderer.invoke(MINDMAP_CHANNELS.saveIntoProject, request),
  setDirty: (dirty) => ipcRenderer.send(MINDMAP_CHANNELS.dirtyChanged, dirty),
  onSaveRequest: listen<[SaveMode, string?]>(MINDMAP_CHANNELS.saveRequest),
  sendSaveRequestAck: (ok, requestId, error) =>
    ipcRenderer.send(MINDMAP_CHANNELS.saveRequestAck, ok, requestId, error),
  onCloseSaveRequest: listen<[]>(MINDMAP_CHANNELS.closeSaveRequest),
  sendCloseSaveResult: (ok) => ipcRenderer.send(MINDMAP_CHANNELS.closeSaveResult, ok),
  onFileRenamed: listen<[string]>(MINDMAP_CHANNELS.fileRenamed),
  openLink: (url) => ipcRenderer.invoke(MINDMAP_CHANNELS.openLink, url),
  readLinkPreview: (url) => ipcRenderer.invoke(MINDMAP_CHANNELS.readLinkPreview, url),
  onMenuCommand: listen<[MindmapMenuCommand]>(MINDMAP_CHANNELS.menuCommand),
  getLanguage: () => ipcRenderer.invoke(APP_CHANNELS.getLanguage),
  onLanguageChanged: listen<[Lang]>(APP_CHANNELS.languageChanged),
  getTheme: () => ipcRenderer.invoke(APP_CHANNELS.getTheme),
  onThemeChanged: listen<[UiTheme]>(APP_CHANNELS.themeChanged),
  getAutoSaveDefault: () => ipcRenderer.invoke(APP_CHANNELS.getAutoSaveDefault),
  onAutoSaveDefaultChanged: listen<[AutoSaveDefault]>(APP_CHANNELS.autoSaveDefaultChanged),
  onChromePressed: listen<[]>(APP_CHANNELS.chromePressed),
}

// ---- export and print: the main handlers and the renderer side are T10's ----

const exporting: MindmapExportApi = {
  onExportRequest: listen<[ExportFormat]>(MINDMAP_CHANNELS.exportRequest),
  onPrintRequest: listen<[]>(MINDMAP_CHANNELS.printRequest),
  exportPng: (request) => ipcRenderer.invoke(MINDMAP_CHANNELS.exportPng, request),
  exportSvg: (request) => ipcRenderer.invoke(MINDMAP_CHANNELS.exportSvg, request),
  exportPdf: (request) => ipcRenderer.invoke(MINDMAP_CHANNELS.exportPdf, request),
  exportMarkdown: (request) => ipcRenderer.invoke(MINDMAP_CHANNELS.exportMarkdown, request),
  print: (request) => ipcRenderer.invoke(MINDMAP_CHANNELS.print, request),
}

// ---- the AI panel's bridge: the panel and the attachment handlers are T12's ----

// The subscription channels are registered once for the whole app by the docs
// main. Without that handler (standalone run) an invoke rejects; the panel
// reads that as "still checking".
const subscription: MindmapSubscriptionApi = {
  statuses: async () =>
    subscriptionStatusMapOf(await ipcRenderer.invoke(SUBSCRIPTION_IPC_CHANNELS.statuses)),
  recheck: async (providers) =>
    subscriptionStatusMapOf(
      await ipcRenderer.invoke(
        SUBSCRIPTION_IPC_CHANNELS.recheck,
        providers ? { providers } : undefined,
      ),
    ),
  login: async (provider, mode) =>
    subscriptionLaunchResultOf(
      await ipcRenderer.invoke(
        SUBSCRIPTION_IPC_CHANNELS.login,
        mode ? { provider, mode } : { provider },
      ),
    ),
  install: async (provider) =>
    subscriptionLaunchResultOf(
      await ipcRenderer.invoke(SUBSCRIPTION_IPC_CHANNELS.install, { provider }),
    ),
  update: async (provider) =>
    subscriptionLaunchResultOf(
      await ipcRenderer.invoke(SUBSCRIPTION_IPC_CHANNELS.update, { provider }),
    ),
  cancelLogin: async (provider) =>
    subscriptionLaunchResultOf(
      await ipcRenderer.invoke(SUBSCRIPTION_IPC_CHANNELS.cancelLogin, { provider }),
    ),
  setMeteredAccepted: async (provider, accepted) =>
    subscriptionMeteredResultOf(
      await ipcRenderer.invoke(SUBSCRIPTION_IPC_CHANNELS.metered, { provider, accepted }),
    ),
  onChanged: (handler) =>
    listen<[unknown]>(SUBSCRIPTION_IPC_CHANNELS.changed)((statuses) =>
      handler(subscriptionStatusMapOf(statuses)),
    ),
  openInstallHelp: async (provider) => {
    await ipcRenderer.invoke(SUBSCRIPTION_INSTALL_HELP_CHANNEL, provider)
  },
}

const ai: MindmapAiApi = {
  pickAttachments: () => ipcRenderer.invoke(MINDMAP_CHANNELS.filesPick),
  addAttachmentPaths: (paths) => ipcRenderer.invoke(MINDMAP_CHANNELS.filesAdd, paths),
  addPastedImage: (data, ext) =>
    ipcRenderer.invoke(MINDMAP_CHANNELS.filesAddPastedImage, data, ext),
  readAttachment: (path, offset, maxChars) =>
    ipcRenderer.invoke(MINDMAP_CHANNELS.filesRead, path, offset, maxChars),
  readAttachmentImage: (path) => ipcRenderer.invoke(MINDMAP_CHANNELS.filesReadImage, path),
  getPathForFile: (file) => webUtils.getPathForFile(file),
  setProvisionalTitle: (title) => ipcRenderer.send(MINDMAP_CHANNELS.provisionalTitle, title),
  openSourcePath: (path) => ipcRenderer.invoke(APP_CHANNELS.openSourcePath, path),
  getAiPanelPrefs: () => ipcRenderer.invoke(APP_CHANNELS.getAiPanelPrefs),
  setAiPanelPrefs: (patch) => ipcRenderer.invoke(APP_CHANNELS.setAiPanelPrefs, patch),
  onAiPanelPrefsChanged: listen<[AiPanelPrefs]>(APP_CHANNELS.aiPanelPrefsChanged),
  getAiSettings: () => ipcRenderer.invoke(AI_CHANNELS.getSettings),
  setAiSettings: (settings) => ipcRenderer.invoke(AI_CHANNELS.setSettings, settings),
  onAiSettingsChanged: listen<[]>(AI_CHANNELS.settingsChanged),
  openAiModelSettings: () => ipcRenderer.invoke(AI_CHANNELS.openModelSettings),
  subscription,
  aiStream: (request) => ipcRenderer.invoke(AI_CHANNELS.stream, request),
  aiStreamCancel: (requestId) => ipcRenderer.invoke(AI_CHANNELS.streamCancel, requestId),
  onAiStream: listen<[AiStreamChunk]>(AI_CHANNELS.streamChunk),
  webSearch: (query, maxResults) => ipcRenderer.invoke(AI_CHANNELS.webSearch, query, maxResults),
  readUrl: (url, offset) => ipcRenderer.invoke(AI_CHANNELS.readUrl, url, offset),
  imageSearch: (query, maxResults) =>
    ipcRenderer.invoke(AI_CHANNELS.imageSearch, query, maxResults),
  generateImage: (op) => ipcRenderer.invoke(MINDMAP_CHANNELS.aiGenerateImage, op),
  fetchImage: (url) => ipcRenderer.invoke(MINDMAP_CHANNELS.fetchImage, url),
  aiToolCapabilities: () => ipcRenderer.invoke(AI_CHANNELS.toolCapabilities),
}

// ---- questions from the in-app MCP server: the renderer answers; T13 asks from the main process ----

const queries: MindmapQueryApi = {
  onOutlineRequest: listen<[]>(MINDMAP_CHANNELS.outlineRequest),
  sendOutlineResult: (reply) => ipcRenderer.send(MINDMAP_CHANNELS.outlineResult, reply),
  onBytesRequest: listen<[]>(MINDMAP_CHANNELS.bytesRequest),
  sendBytesResult: (reply) => ipcRenderer.send(MINDMAP_CHANNELS.bytesResult, reply),
}

// ---- a generation request handed over by the shell: T16 ----

const handoff: MindmapHandoffApi = {
  takeHandoff: () => ipcRenderer.invoke(MINDMAP_CHANNELS.handoffTake),
  notifyHandoffRunStarted: (report) => ipcRenderer.send(MINDMAP_CHANNELS.handoffRunStarted, report),
}

// ---- a new tab that starts with given content: T17 ----

const seed: MindmapSeedApi = {
  takeSeed: () => ipcRenderer.invoke(MINDMAP_CHANNELS.seedTake),
}

// ---- "make another document from this one": T18 ----

const makeFrom: MindmapMakeFromApi = {
  makeFromDocument: () => ipcRenderer.send(MINDMAP_CHANNELS.makeFromDocument),
}

// ---- crash-recovery copies ----

const recovery: MindmapRecoveryApi = {
  writeRecoveryCopy: (request) => ipcRenderer.invoke(MINDMAP_CHANNELS.recoveryCopy, request),
  onRecoveryCopyNow: listen<[number]>(MINDMAP_CHANNELS.recoveryCopyNow),
  sendRecoveryCopyNowDone: (generation, error) =>
    ipcRenderer.send(MINDMAP_CHANNELS.recoveryCopyNowDone, generation, error),
  onRecoveryReset: listen<[]>(MINDMAP_CHANNELS.recoveryReset),
}

const api: MindmapApi = {
  ...core,
  ...exporting,
  ...ai,
  ...queries,
  ...handoff,
  ...seed,
  ...makeFrom,
  ...recovery,
}

contextBridge.exposeInMainWorld('mindmapApi', api)
// Google Drive for this editor's AI: search and read only (decision 0033)
contextBridge.exposeInMainWorld('aiOfficeDriveAi', driveAiBridge())
contextBridge.exposeInMainWorld('aiOfficeOutbound', outboundBridge())
// the person's MCP servers for this editor's AI: list and call approved tools (the shell checks each)
contextBridge.exposeInMainWorld('aiOfficeMcpTools', mcpToolsBridge())
// the person's skills: the AI panel's `/` list and skill reads, skill cards (shell main checks each)
contextBridge.exposeInMainWorld(USER_SKILLS_BRIDGE_KEY, userSkillsBridge())
// The shell's document picker, for this editor's AI attach button
contextBridge.exposeInMainWorld(DOC_ATTACH_BRIDGE_KEY, docAttachBridge())
// The shell's split panes: this view's pane role, and its way to ask for focus
contextBridge.exposeInMainWorld(SPLIT_PANE_BRIDGE_KEY, splitPaneBridge(ipcRenderer))
// chat persistence: the shell registers the shared project:* handlers once
contextBridge.exposeInMainWorld('projectApi', projectChatBridge(ipcRenderer))
// project folders (decision 0088): main identifies this window, the bridge forwards ids only
contextBridge.exposeInMainWorld(PROJECT_FOLDER_BRIDGE_KEY, projectFolderBridge(ipcRenderer))

// open documents dragged from the OS onto this tab as a new shell tab
installDropOpenBridge()
