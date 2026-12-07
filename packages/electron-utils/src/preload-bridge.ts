/**
 * Pure, Electron-free preload bridge builder and reusable IPC method-group
 * factories shared across all 10 office app preloads.
 *
 * Preload scripts inject `{ contextBridge, ipcRenderer, webUtils }` from
 * `'electron'` so this module remains 100% unit-testable without an Electron
 * runtime and safe for single-file sandboxed preload bundling.
 */

export interface PreloadIpcRendererLike {
  invoke(channel: string, ...args: unknown[]): Promise<unknown>
  send(channel: string, ...args: unknown[]): void
  sendSync?(channel: string, ...args: unknown[]): unknown
  on(channel: string, listener: (event: unknown, ...args: unknown[]) => void): unknown
  once?(channel: string, listener: (event: unknown, ...args: unknown[]) => void): unknown
  removeListener(channel: string, listener: (event: unknown, ...args: unknown[]) => void): unknown
}

export interface PreloadContextBridgeLike {
  exposeInMainWorld(apiKey: string, api: unknown): void
}

export interface PreloadWebUtilsLike {
  getPathForFile(file: File): string
}

export interface PreloadBridgeRuntime {
  readonly contextBridge: PreloadContextBridgeLike
  readonly ipcRenderer: PreloadIpcRendererLike
  readonly webUtils?: PreloadWebUtilsLike
}

/**
 * Low-level typed IPC helper primitives bound to an injected `ipcRenderer`:
 * - `invoke`: typed Promise invoker forwarding args
 * - `invokeMapped`: invoker with normalization/mapping and optional fail-closed fallback
 * - `send`: typed fire-and-forget sender
 * - `listen`: typed event subscriber returning an idempotent unsubscribe closure
 * - `once`: single-shot event subscriber returning an idempotent unsubscribe closure
 */
export interface PreloadIpcHelpers {
  invoke<Args extends unknown[] = [], Result = unknown>(
    channel: string,
  ): (...args: Args) => Promise<Result>
  invokeMapped<Args extends unknown[] = [], Raw = unknown, Result = Raw>(
    channel: string,
    map: (raw: Raw) => Result,
    fallback?: () => Result,
  ): (...args: Args) => Promise<Result>
  send<Args extends unknown[] = []>(channel: string): (...args: Args) => void
  listen<Args extends unknown[] = []>(
    channel: string,
    transform?: (...raw: unknown[]) => Args | undefined,
  ): (handler: (...args: Args) => void) => () => void
  once<Args extends unknown[] = []>(
    channel: string,
    transform?: (...raw: unknown[]) => Args | undefined,
  ): (handler: (...args: Args) => void) => () => void
}

export function createPreloadHelpers(ipc: PreloadIpcRendererLike): PreloadIpcHelpers {
  return {
    invoke<Args extends unknown[] = [], Result = unknown>(channel: string) {
      return (...args: Args) => ipc.invoke(channel, ...args) as Promise<Result>
    },

    invokeMapped<Args extends unknown[] = [], Raw = unknown, Result = Raw>(
      channel: string,
      map: (raw: Raw) => Result,
      fallback?: () => Result,
    ) {
      return async (...args: Args): Promise<Result> => {
        try {
          const raw = (await ipc.invoke(channel, ...args)) as Raw
          return map(raw)
        } catch (err) {
          if (fallback) return fallback()
          throw err
        }
      }
    },

    send<Args extends unknown[] = []>(channel: string) {
      return (...args: Args) => {
        ipc.send(channel, ...args)
      }
    },

    listen<Args extends unknown[] = []>(
      channel: string,
      transform?: (...raw: unknown[]) => Args | undefined,
    ) {
      return (handler: (...args: Args) => void): (() => void) => {
        const listener = (_event: unknown, ...raw: unknown[]) => {
          if (!transform) {
            handler(...(raw as Args))
            return
          }
          const mapped = transform(...raw)
          if (mapped !== undefined) handler(...mapped)
        }
        ipc.on(channel, listener)
        let active = true
        return () => {
          if (!active) return
          active = false
          ipc.removeListener(channel, listener)
        }
      }
    },

    once<Args extends unknown[] = []>(
      channel: string,
      transform?: (...raw: unknown[]) => Args | undefined,
    ) {
      return (handler: (...args: Args) => void): (() => void) => {
        let active = true
        const listener = (_event: unknown, ...raw: unknown[]) => {
          if (!active) return
          active = false
          ipc.removeListener(channel, listener)
          if (!transform) {
            handler(...(raw as Args))
            return
          }
          const mapped = transform(...raw)
          if (mapped !== undefined) handler(...mapped)
        }
        if (ipc.once) ipc.once(channel, listener)
        else ipc.on(channel, listener)
        return () => {
          if (!active) return
          active = false
          ipc.removeListener(channel, listener)
        }
      }
    },
  }
}

// ---- Reusable channel-group builders ----

export const DEFAULT_APP_PREFS_CHANNELS = {
  getLanguage: 'app:get-language',
  languageChanged: 'app:language-changed',
  getTheme: 'app:get-theme',
  themeChanged: 'app:theme-changed',
  getAutoSaveDefault: 'app:get-auto-save-default',
  autoSaveDefaultChanged: 'app:auto-save-default-changed',
  getAiPanelPrefs: 'app:get-ai-panel-prefs',
  setAiPanelPrefs: 'app:set-ai-panel-prefs',
  aiPanelPrefsChanged: 'app:ai-panel-prefs-changed',
  chromePressed: 'app:chrome-pressed',
} as const

export interface AppPrefsPreloadGroup<
  Lang = 'en' | 'ko',
  UiTheme = string,
  AutoSave = unknown,
  PanelPrefs = unknown,
> {
  getLanguage(): Promise<Lang>
  onLanguageChanged(handler: (lang: Lang) => void): () => void
  getTheme(): Promise<UiTheme>
  onThemeChanged(handler: (theme: UiTheme) => void): () => void
  getAutoSaveDefault(): Promise<AutoSave>
  onAutoSaveDefaultChanged(handler: (value: AutoSave) => void): () => void
  getAiPanelPrefs(): Promise<PanelPrefs>
  setAiPanelPrefs(patch: Partial<PanelPrefs>): Promise<unknown>
  onAiPanelPrefsChanged(handler: (prefs: PanelPrefs) => void): () => void
  onChromePressed(handler: () => void): () => void
}

export function appPrefsBridgeGroup<
  Lang = 'en' | 'ko',
  UiTheme = string,
  AutoSave = unknown,
  PanelPrefs = unknown,
>(
  ipc: PreloadIpcRendererLike,
  channels?: Partial<Record<keyof typeof DEFAULT_APP_PREFS_CHANNELS, string>>,
): AppPrefsPreloadGroup<Lang, UiTheme, AutoSave, PanelPrefs> {
  const ch = { ...DEFAULT_APP_PREFS_CHANNELS, ...channels }
  const h = createPreloadHelpers(ipc)
  return {
    getLanguage: h.invoke<[], Lang>(ch.getLanguage),
    onLanguageChanged: h.listen<[Lang]>(ch.languageChanged),
    getTheme: h.invoke<[], UiTheme>(ch.getTheme),
    onThemeChanged: h.listen<[UiTheme]>(ch.themeChanged),
    getAutoSaveDefault: h.invoke<[], AutoSave>(ch.getAutoSaveDefault),
    onAutoSaveDefaultChanged: h.listen<[AutoSave]>(ch.autoSaveDefaultChanged),
    getAiPanelPrefs: h.invoke<[], PanelPrefs>(ch.getAiPanelPrefs),
    setAiPanelPrefs: h.invoke<[Partial<PanelPrefs>], unknown>(ch.setAiPanelPrefs),
    onAiPanelPrefsChanged: h.listen<[PanelPrefs]>(ch.aiPanelPrefsChanged),
    onChromePressed: h.listen<[]>(ch.chromePressed),
  }
}

export function documentThemeBridgeGroup<DocTheme extends string = 'follow' | 'light' | 'dark'>(
  ipc: PreloadIpcRendererLike,
  channels?: { getDocumentTheme?: string; documentThemeChanged?: string },
): {
  getDocumentTheme(): Promise<DocTheme>
  onDocumentThemeChanged(handler: (theme: DocTheme) => void): () => void
} {
  const h = createPreloadHelpers(ipc)
  return {
    getDocumentTheme: h.invoke<[], DocTheme>(
      channels?.getDocumentTheme ?? 'app:get-document-theme',
    ),
    onDocumentThemeChanged: h.listen<[DocTheme]>(
      channels?.documentThemeChanged ?? 'app:document-theme-changed',
    ),
  }
}

export const DEFAULT_AI_CORE_CHANNELS = {
  getSettings: 'ai:get-settings',
  setSettings: 'ai:set-settings',
  settingsChanged: 'ai:settings-changed',
  openModelSettings: 'ai:open-model-settings',
  stream: 'ai:stream',
  streamCancel: 'ai:stream-cancel',
  streamChunk: 'ai:stream-chunk',
  webSearch: 'ai:web-search',
  readUrl: 'ai:read-url',
  imageSearch: 'ai:image-search',
  toolCapabilities: 'ai:tool-capabilities',
} as const

export interface AiCorePreloadGroup<
  AiSettings = unknown,
  AiStreamRequest = unknown,
  AiStreamChunk = unknown,
> {
  getAiSettings(): Promise<AiSettings>
  setAiSettings(settings: AiSettings): Promise<unknown>
  onAiSettingsChanged(handler: (settings: AiSettings) => void): () => void
  openAiModelSettings(): Promise<unknown>
  aiStream(req: AiStreamRequest): Promise<unknown>
  aiStreamCancel(requestId: string): void
  onAiStream(handler: (chunk: AiStreamChunk) => void): () => void
  webSearch?: (query: string, maxResults?: number) => Promise<unknown>
  readUrl?: (url: string, offset?: number) => Promise<unknown>
  imageSearch?: (query: string, maxResults?: number) => Promise<unknown>
  aiToolCapabilities?: () => Promise<unknown>
}

export function aiCoreBridgeGroup<
  AiSettings = unknown,
  AiStreamRequest = unknown,
  AiStreamChunk = unknown,
>(
  ipc: PreloadIpcRendererLike,
  options?: {
    channels?: Partial<Record<keyof typeof DEFAULT_AI_CORE_CHANNELS, string>>
    includeSearch?: boolean
    includeImageSearch?: boolean
    includeToolCapabilities?: boolean
  },
): AiCorePreloadGroup<AiSettings, AiStreamRequest, AiStreamChunk> {
  const ch = { ...DEFAULT_AI_CORE_CHANNELS, ...options?.channels }
  const h = createPreloadHelpers(ipc)
  const group: AiCorePreloadGroup<AiSettings, AiStreamRequest, AiStreamChunk> = {
    getAiSettings: h.invoke<[], AiSettings>(ch.getSettings),
    setAiSettings: h.invoke<[AiSettings], unknown>(ch.setSettings),
    onAiSettingsChanged: h.listen<[AiSettings]>(ch.settingsChanged),
    openAiModelSettings: h.invoke<[], unknown>(ch.openModelSettings),
    aiStream: h.invoke<[AiStreamRequest], unknown>(ch.stream),
    aiStreamCancel: h.send<[string]>(ch.streamCancel),
    onAiStream: h.listen<[AiStreamChunk]>(ch.streamChunk),
  }
  if (options?.includeSearch) {
    group.webSearch = h.invoke<[string, number?], unknown>(ch.webSearch)
    group.readUrl = h.invoke<[string, number?], unknown>(ch.readUrl)
  }
  if (options?.includeImageSearch) {
    group.imageSearch = h.invoke<[string, number?], unknown>(ch.imageSearch)
  }
  if (options?.includeToolCapabilities) {
    group.aiToolCapabilities = h.invoke<[], unknown>(ch.toolCapabilities)
  }
  return group
}

export interface AttachmentsPreloadGroup<
  AddResult = unknown,
  ReadResult = unknown,
  ImageResult = unknown,
> {
  pickAttachments(): Promise<AddResult | null>
  addAttachmentPaths(paths: string[]): Promise<AddResult>
  addPastedImage(data: ArrayBuffer, ext: string): Promise<AddResult>
  readAttachment(path: string, offset: number, maxChars: number): Promise<ReadResult>
  readAttachmentImage(path: string): Promise<ImageResult>
  getPathForFile(file: File): string
}

export function attachmentsBridgeGroup<
  AddResult = unknown,
  ReadResult = unknown,
  ImageResult = unknown,
>(
  ipc: PreloadIpcRendererLike,
  webUtils: PreloadWebUtilsLike,
  channels: {
    readonly filesPick: string
    readonly filesAdd: string
    readonly filesAddPastedImage: string
    readonly filesRead: string
    readonly filesReadImage: string
  },
): AttachmentsPreloadGroup<AddResult, ReadResult, ImageResult> {
  const h = createPreloadHelpers(ipc)
  return {
    pickAttachments: h.invoke<[], AddResult | null>(channels.filesPick),
    addAttachmentPaths: h.invoke<[string[]], AddResult>(channels.filesAdd),
    addPastedImage: h.invoke<[ArrayBuffer, string], AddResult>(channels.filesAddPastedImage),
    readAttachment: h.invoke<[string, number, number], ReadResult>(channels.filesRead),
    readAttachmentImage: h.invoke<[string], ImageResult>(channels.filesReadImage),
    getPathForFile: (file: File) => webUtils.getPathForFile(file),
  }
}

/** Shared `window.projectApi` bridge (identical across all 10 office apps). */
export interface ProjectChatBridge {
  resolveChat(args: unknown): Promise<unknown>
  appendChat(args: unknown): Promise<unknown>
  loadChat(args: unknown): Promise<unknown>
  rebindChat(args: unknown): Promise<unknown>
}

export function projectChatBridge(ipc: PreloadIpcRendererLike): ProjectChatBridge {
  const h = createPreloadHelpers(ipc)
  return {
    resolveChat: h.invoke<[unknown], unknown>('project:resolveChat'),
    appendChat: h.invoke<[unknown], unknown>('project:appendChat'),
    loadChat: h.invoke<[unknown], unknown>('project:loadChat'),
    rebindChat: h.invoke<[unknown], unknown>('project:rebindChat'),
  }
}

/** Shared `window.aiNamingApi` bridge (used by docs, sheets, slides, markdown, html). */
export interface AiNamingBridge {
  suggestFileName(input: { content: string }): Promise<unknown>
}

export function aiNamingBridge(
  ipc: PreloadIpcRendererLike,
  channel = 'ai:suggest-file-name',
): AiNamingBridge {
  const h = createPreloadHelpers(ipc)
  return {
    suggestFileName: h.invoke<[{ content: string }], unknown>(channel),
  }
}

export interface SubscriptionBridgeChannels {
  readonly statuses: string
  readonly recheck: string
  readonly login: string
  readonly install: string
  readonly update: string
  readonly cancelLogin: string
  readonly metered: string
  readonly changed: string
  readonly installHelp?: string
}

export interface SubscriptionBridgeOptions<
  StatusMap,
  LaunchResult,
  MeteredResult,
  ProviderId extends string = string,
> {
  readonly channels: SubscriptionBridgeChannels
  readonly statusMapOf: (raw: unknown) => StatusMap
  readonly launchResultOf: (raw: unknown) => LaunchResult
  readonly meteredResultOf?: (raw: unknown) => MeteredResult
  readonly isProviderId?: (value: unknown) => value is ProviderId
}

export interface SubscriptionBridge<
  StatusMap,
  LaunchResult,
  MeteredResult,
  ProviderId extends string = string,
  LoginMode extends string = string,
> {
  statuses(): Promise<StatusMap>
  recheck(providers?: ProviderId[]): Promise<StatusMap>
  login(provider: ProviderId, mode?: LoginMode): Promise<LaunchResult>
  install(provider: ProviderId): Promise<LaunchResult>
  update(provider: ProviderId): Promise<LaunchResult>
  cancelLogin(provider: ProviderId): Promise<LaunchResult>
  setMeteredAccepted(provider: ProviderId, accepted: boolean): Promise<MeteredResult>
  onChanged(handler: (statuses: StatusMap) => void): () => void
  openInstallHelp?: (provider: ProviderId) => Promise<void>
}

/**
 * Shared subscription preload bridge factory. Callers inject provider parser
 * functions so `@seuoffice/electron-utils` stays free of `@seuoffice/ai-provider`.
 */
export function subscriptionBridge<
  StatusMap,
  LaunchResult,
  MeteredResult = unknown,
  ProviderId extends string = string,
  LoginMode extends string = string,
>(
  ipc: PreloadIpcRendererLike,
  options: SubscriptionBridgeOptions<StatusMap, LaunchResult, MeteredResult, ProviderId>,
): SubscriptionBridge<StatusMap, LaunchResult, MeteredResult, ProviderId, LoginMode> {
  const { channels, statusMapOf, launchResultOf, meteredResultOf, isProviderId } = options
  const h = createPreloadHelpers(ipc)
  const filterProviders = (providers?: ProviderId[]): ProviderId[] | undefined => {
    if (!providers) return undefined
    return isProviderId ? providers.filter(isProviderId) : providers
  }

  const bridge: SubscriptionBridge<StatusMap, LaunchResult, MeteredResult, ProviderId, LoginMode> =
    {
      statuses: () => ipc.invoke(channels.statuses).then(statusMapOf),
      recheck: (providers) =>
        ipc.invoke(channels.recheck, filterProviders(providers)).then(statusMapOf),
      login: (provider, mode) => ipc.invoke(channels.login, provider, mode).then(launchResultOf),
      install: (provider) => ipc.invoke(channels.install, provider).then(launchResultOf),
      update: (provider) => ipc.invoke(channels.update, provider).then(launchResultOf),
      cancelLogin: (provider) => ipc.invoke(channels.cancelLogin, provider).then(launchResultOf),
      setMeteredAccepted: (provider, accepted) =>
        ipc
          .invoke(channels.metered, provider, accepted)
          .then((raw) => (meteredResultOf ? meteredResultOf(raw) : (raw as MeteredResult))),
      onChanged: h.listen<[StatusMap]>(channels.changed, (raw) => [statusMapOf(raw)]),
    }

  if (channels.installHelp) {
    const helpChannel = channels.installHelp
    bridge.openInstallHelp = async (provider) => {
      await ipc.invoke(helpChannel, provider)
    }
  }
  return bridge
}

// ---- Top-level preload orchestrator ----

export interface PreloadBridgeSpec<TMainApi extends object> {
  readonly runtime: PreloadBridgeRuntime
  /** Primary global key on `window` (e.g. `'desktop'`, `'desktopApi'`, `'slidesApi'`, `'pdfApi'`). */
  readonly apiKey: string
  /** Construct the primary app API using typed `helpers`. */
  readonly createApi: (helpers: PreloadIpcHelpers) => TMainApi
  /** Optional additional global bridges exposed alongside `apiKey`. */
  readonly extraBridges?: Readonly<Record<string, unknown>>
  /** Optional post-expose hook (e.g. `installDropOpenBridge`). */
  readonly onAfterExpose?: () => void
}

/**
 * Build and expose a typed preload bridge through `runtime.contextBridge`.
 * Returns the constructed primary API and full map of exposed globals for testing.
 */
export function createPreloadBridge<TMainApi extends object>(
  spec: PreloadBridgeSpec<TMainApi>,
): { api: TMainApi; exposed: Readonly<Record<string, unknown>> } {
  const helpers = createPreloadHelpers(spec.runtime.ipcRenderer)
  const api = spec.createApi(helpers)
  const exposed: Record<string, unknown> = { [spec.apiKey]: api }

  spec.runtime.contextBridge.exposeInMainWorld(spec.apiKey, api)
  if (spec.extraBridges) {
    for (const [key, value] of Object.entries(spec.extraBridges)) {
      if (value === undefined) continue
      spec.runtime.contextBridge.exposeInMainWorld(key, value)
      exposed[key] = value
    }
  }
  spec.onAfterExpose?.()
  return { api, exposed }
}
