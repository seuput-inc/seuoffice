/**
 * Preload of the diagram editor: `window.diagramApi` for the editor page, and
 * the shell's shared bridges the other editors also expose (the AI panel's
 * included). It runs in the editor page only; the draw.io frame inside it
 * gets nothing from here.
 */
import { createPreloadHelpers, projectChatBridge } from '@seuoffice/electron-utils/preload-bridge'
import { contextBridge, ipcRenderer, webUtils } from 'electron'
import type { AiStreamChunk } from '@seuoffice/ai-provider'
import { SUBSCRIPTION_IPC_CHANNELS } from '@seuoffice/ai-provider/browser'
import type { AiPanelPrefs } from '@seuoffice/ui'
import { SPLIT_PANE_BRIDGE_KEY, splitPaneBridge } from '@seuoffice/electron-utils/split-pane-bridge'
import {
  PROJECT_FOLDER_BRIDGE_KEY,
  projectFolderBridge,
} from '@seuoffice/electron-utils/project-folder-bridge'
import { installDropOpenBridge } from '@seuoffice/electron-utils/drop-open'
import { driveAiBridge } from '@seuoffice/electron-utils/drive-ai-bridge'
import { mcpToolsBridge } from '@seuoffice/electron-utils/mcp-tools-bridge'
import { outboundBridge } from '@seuoffice/electron-utils/outbound-bridge'
import { userSkillsBridge } from '@seuoffice/electron-utils/user-skills-bridge'
import { USER_SKILLS_BRIDGE_KEY } from '@seuoffice/electron-utils/user-skills-channels'
import { docAttachBridge } from '@seuoffice/electron-utils/doc-attach-bridge'
import { DOC_ATTACH_BRIDGE_KEY } from '@seuoffice/electron-utils/doc-attach-channels'
import type { Lang } from '@seuoffice/i18n'
import { AI_CHANNELS, APP_CHANNELS, DIAGRAM_CHANNELS } from '../shared/ipc'
import type {
  AutoSaveDefault,
  DiagramAiApi,
  DiagramApi,
  DiagramApplyQuery,
  DiagramCoreApi,
  DiagramExportApi,
  DiagramHeadlessApi,
  DiagramMenuCommand,
  DiagramQueryApi,
  DiagramReadQuery,
  DiagramRecoveryApi,
  ExportFormat,
  SaveRequestMode,
  UiTheme,
} from '../shared/ipc'
import {
  SUBSCRIPTION_INSTALL_HELP_CHANNEL,
  subscriptionLaunchResultOf,
  subscriptionMeteredResultOf,
  subscriptionStatusMapOf,
} from '../shared/subscription-api'
import type { DiagramSubscriptionApi } from '../shared/subscription-api'

/** Subscribes to a channel the main process sends on; the handler call returns the way to stop. */
const { listen } = createPreloadHelpers(ipcRenderer)

const core: DiagramCoreApi = {
  consumePending: () => ipcRenderer.invoke(DIAGRAM_CHANNELS.consumePending),
  openFile: (path) => ipcRenderer.invoke(DIAGRAM_CHANNELS.openFile, path),
  saveTarget: (request) => ipcRenderer.invoke(DIAGRAM_CHANNELS.saveTarget, request),
  save: (request) => ipcRenderer.invoke(DIAGRAM_CHANNELS.save, request),
  saveIntoProject: (request) => ipcRenderer.invoke(DIAGRAM_CHANNELS.saveIntoProject, request),
  setDirty: (dirty) => ipcRenderer.send(DIAGRAM_CHANNELS.dirtyChanged, dirty),
  onSaveRequest: listen<[SaveRequestMode, string?]>(DIAGRAM_CHANNELS.saveRequest),
  sendSaveRequestAck: (ok, requestId) =>
    ipcRenderer.send(DIAGRAM_CHANNELS.saveRequestAck, ok, requestId),
  onCloseSaveRequest: listen<[]>(DIAGRAM_CHANNELS.closeSaveRequest),
  sendCloseSaveResult: (ok) => ipcRenderer.send(DIAGRAM_CHANNELS.closeSaveResult, ok),
  onFileRenamed: listen<[string]>(DIAGRAM_CHANNELS.fileRenamed),
  openLink: (url) => ipcRenderer.invoke(DIAGRAM_CHANNELS.openLink, url),
  openHelp: () => ipcRenderer.send(DIAGRAM_CHANNELS.openHelp),
  openFailed: (message) => ipcRenderer.invoke(DIAGRAM_CHANNELS.openFailed, message),
  onMenuCommand: listen<[DiagramMenuCommand]>(DIAGRAM_CHANNELS.menuCommand),
  getLanguage: () => ipcRenderer.invoke(APP_CHANNELS.getLanguage),
  onLanguageChanged: listen<[Lang]>(APP_CHANNELS.languageChanged),
  getTheme: () => ipcRenderer.invoke(APP_CHANNELS.getTheme),
  onThemeChanged: listen<[UiTheme]>(APP_CHANNELS.themeChanged),
  getAutoSaveDefault: () => ipcRenderer.invoke(APP_CHANNELS.getAutoSaveDefault),
  onAutoSaveDefaultChanged: listen<[AutoSaveDefault]>(APP_CHANNELS.autoSaveDefaultChanged),
  onChromePressed: listen<[]>(APP_CHANNELS.chromePressed),
  takeSeed: () => ipcRenderer.invoke(DIAGRAM_CHANNELS.seedTake),
  recoveryInitialized: (token, ok, error) =>
    ipcRenderer.invoke(DIAGRAM_CHANNELS.recoveryInitialized, token, ok, error),
}

const exporting: DiagramExportApi = {
  onExportRequest: listen<[ExportFormat]>(DIAGRAM_CHANNELS.exportRequest),
  onPrintRequest: listen<[]>(DIAGRAM_CHANNELS.printRequest),
  exportImages: (request) => ipcRenderer.invoke(DIAGRAM_CHANNELS.exportImages, request),
  exportPdf: (request) => ipcRenderer.invoke(DIAGRAM_CHANNELS.exportPdf, request),
  print: (request) => ipcRenderer.invoke(DIAGRAM_CHANNELS.print, request),
}

const recovery: DiagramRecoveryApi = {
  writeRecoveryCopy: (request) => ipcRenderer.invoke(DIAGRAM_CHANNELS.recoveryCopy, request),
  onRecoveryCopyNow: listen<[number]>(DIAGRAM_CHANNELS.recoveryCopyNow),
  sendRecoveryCopyNowDone: (generation, error) =>
    ipcRenderer.send(DIAGRAM_CHANNELS.recoveryCopyNowDone, generation, error),
  onRecoveryReset: listen<[]>(DIAGRAM_CHANNELS.recoveryReset),
}

const queries: DiagramQueryApi = {
  onReadRequest: listen<[DiagramReadQuery]>(DIAGRAM_CHANNELS.readRequest),
  sendReadResult: (reply) => ipcRenderer.send(DIAGRAM_CHANNELS.readResult, reply),
  onApplyRequest: listen<[DiagramApplyQuery]>(DIAGRAM_CHANNELS.applyRequest),
  sendApplyResult: (reply) => ipcRenderer.send(DIAGRAM_CHANNELS.applyResult, reply),
  onBytesRequest: listen<[]>(DIAGRAM_CHANNELS.bytesRequest),
  sendBytesResult: (reply) => ipcRenderer.send(DIAGRAM_CHANNELS.bytesResult, reply),
}

const headless: DiagramHeadlessApi = {
  headlessJob: () => ipcRenderer.invoke(DIAGRAM_CHANNELS.headlessJob),
  headlessDone: (report) => ipcRenderer.send(DIAGRAM_CHANNELS.headlessDone, report),
}

// ---- the AI panel's bridge ----

// The subscription channels are registered once for the whole app by the docs
// main. Without that handler (standalone run) an invoke rejects; the panel
// reads that as "still checking".
const subscription: DiagramSubscriptionApi = {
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

const ai: DiagramAiApi = {
  pickAttachments: () => ipcRenderer.invoke(DIAGRAM_CHANNELS.filesPick),
  addAttachmentPaths: (paths) => ipcRenderer.invoke(DIAGRAM_CHANNELS.filesAdd, paths),
  addPastedImage: (data, ext) =>
    ipcRenderer.invoke(DIAGRAM_CHANNELS.filesAddPastedImage, data, ext),
  readAttachment: (path, offset, maxChars) =>
    ipcRenderer.invoke(DIAGRAM_CHANNELS.filesRead, path, offset, maxChars),
  readAttachmentImage: (path) => ipcRenderer.invoke(DIAGRAM_CHANNELS.filesReadImage, path),
  getPathForFile: (file) => webUtils.getPathForFile(file),
  setProvisionalTitle: (title) => ipcRenderer.send(DIAGRAM_CHANNELS.provisionalTitle, title),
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
}

const api: DiagramApi = { ...core, ...exporting, ...recovery, ...queries, ...headless, ...ai }

contextBridge.exposeInMainWorld('diagramApi', api)
// chat persistence: the shell registers the shared project:* handlers once
contextBridge.exposeInMainWorld('projectApi', projectChatBridge(ipcRenderer))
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
// project folders (decision 0088): main identifies this window, the bridge forwards ids only
contextBridge.exposeInMainWorld(PROJECT_FOLDER_BRIDGE_KEY, projectFolderBridge(ipcRenderer))
// documents dragged from the OS onto this tab open as a new shell tab
installDropOpenBridge()
