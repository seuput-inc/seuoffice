/**
 * The mind map's AI panel: the same parts and rules as the other editors'
 * panels (the send gate, the connect prompt, the first-connection notice, the
 * blocked-run notice, the shared run-error wording), with the map's own skill.
 *
 * Every run is one AI turn and gets one undo point (`MapTurn`): the list under
 * the chat takes a turn back, the sheets it added included. Each edit the AI
 * makes is also an ordinary step of the map's history, so Ctrl+Z works on it.
 *
 * A run can be started from outside with `request` (text plus files to
 * attach). It takes the same way as the send button: the files land in the
 * composer, the text in its box, and the send gate decides. When the gate
 * holds or refuses the request, both stay in the composer.
 */
import {
  aiPanelWidthAtPointer,
  AiPanelSideButton,
  AiBlockedNotice,
  AiComposer,
  AiConnectPrompt,
  AiEmptyState,
  AiFirstConnectionNotice,
  AiInputTruncatedNotice,
  AiMark,
  AiModelPicker,
  AiReplyToolbar,
  AiToolStepList,
  AiToolsUnsupportedNotice,
  type AiModelPickerBridge,
  AiQueueStrip,
  AI_QUEUE_LABELS,
  AiSubscriptionUsageLine,
  aiSubscriptionText,
  AiReplyProgress,
  AiUsageChip,
  addTokenUsage,
  type AiTokenUsageView,
  clampAiPanelWidth,
  ComposerAttachments,
  createFileNav,
  IconClock,
  IconNewChat,
  IconSidebarCollapse,
  Markdown,
  saveAiPanelWidth,
  SentAttachments,
  useAiPanelResize,
  useAiSendGate,
  useChatRunQueue,
  DriveAttachButton,
  type DriveAttachPicked,
  DocAttachButton,
  McpPermissionCard,
  McpServerButton,
  useMcpWindow,
  NO_SKILL_USE,
  SentSkillChips,
  skillChipRefsOf,
  useComposerSkills,
  panelUserSkills,
  SkillUsedNotes,
  useSkillProposals,
  useSkillTemplates,
  createHandedRun,
  type TemplateDocument,
  type SkillChipRef,
  type SkillUse,
  docMentionActions,
  type AiComposerDocs,
  panelProjectSkill,
  placeRemoteEntries,
  useProjectPanel,
  type ProjectChatEntry,
  type ProjectChatOpened,
  type ProjectMemoryLine,
} from '@seuoffice/ui'
import { useEffect, useRef, useState } from 'react'
import type { PointerEvent as ReactPointerEvent, ReactElement } from 'react'
import {
  AgentLoop,
  composeWithDrive,
  windowMcpState,
  windowMcpUsableServers,
  toolStepLabel,
} from '@seuoffice/agent-core'
import type { AgentImage, IpcStreamError } from '@seuoffice/agent-core'
import type { ChatMessage, ProjectEditor } from '@seuoffice/project-store'
import type {
  AiSettings,
  AiSubscriptionProviderId,
  AiSubscriptionUsage,
} from '@seuoffice/ai-provider'
import { localModelCapabilities } from '@seuoffice/ai-provider/browser'
import { ATTACHMENT_IMAGE_EXTS } from '../../shared/ipc'
import type { AttachmentAddResult, AttachmentMeta, MindmapAiApi } from '../../shared/ipc'
import { t as tGlobal, useI18n } from '../i18n/locale'
import { aiLangDirective } from './lang-directive'
import { createMindmapSkill } from './mindmap-skill'
import { createFilesSkill } from './files-skill'
import { createSearchSkill } from './search-skill'
import { createElectronTransport } from './transport'
import { blockedRunFor, mergeSubscriptionUsage, type BlockedRun } from './connection'
import { useSubscriptionConnection } from './subscription-client'
import { blankNewMapSheet, type MapAiHost, MapTurn, revertTurn } from './map-tools'
import sendEnterOn from './assets/send-enter-on.png'
import sendEnterOff from './assets/send-enter-off.png'
import sendStop from './assets/send-stop.png'
import attachIcon from './assets/attach-icon.png'
import { isRtlLang } from '@seuoffice/i18n'

/** A run asked for from outside the panel (a request handed over to a new map). A new `nonce` starts one. */
export interface MindmapAiRequest {
  nonce: number
  /** what the user asked for; may be empty when only files were handed over */
  text: string
  /** files to attach before the run, in this order (local paths) */
  attachmentPaths?: readonly string[]
}

/** A run is starting: what it was sent with. */
export interface MindmapAiRunStart {
  text: string
  attachments: AttachmentMeta[]
}

/** [chip label, composer prefill] */
const STARTERS = [
  ['aiStarterNewMap', 'aiStarterNewMapPrompt'],
  ['aiStarterExpand', 'aiStarterExpandPrompt'],
  ['aiStarterTidy', 'aiStarterTidyPrompt'],
  ['aiStarterSummarize', 'aiStarterSummarizePrompt'],
] as const

/** clipboard bitmap MIME → attachment extension (matches ATTACHMENT_IMAGE_EXTS) */
const PASTE_MIME_EXT: Record<string, string> = {
  'image/png': 'png',
  'image/jpeg': 'jpg',
  'image/gif': 'gif',
  'image/webp': 'webp',
}
const MAX_IMAGES_PER_MESSAGE = 20
const PANEL_WIDTH_KEY = 'mindmap-ai-panel-width'
const MAX_TURNS_KEPT = 20
const TOOL_OUTPUT_MAX_CHARS = 2000

/** The AI part of the preload bridge. A preload from an older build may lack any of it. */
function aiApi(): Partial<MindmapAiApi> {
  return (window.mindmapApi as Partial<MindmapAiApi> | undefined) ?? {}
}

/** Stored attachment records as chips (a record without a path is not shown) */
function storedAttachments(list: ChatMessage['attachments']): AttachmentMeta[] | undefined {
  const shown = list
    ?.filter((a) => a.path)
    .map((a) => ({
      name: a.name,
      path: a.path ?? '',
      ext: a.ext ?? '',
      sizeBytes: a.sizeBytes ?? 0,
    }))
  return shown && shown.length > 0 ? shown : undefined
}

const MODEL_BRIDGE: AiModelPickerBridge = {
  getSettings: () =>
    aiApi().getAiSettings?.() ?? Promise.reject(new Error('the AI settings cannot be read')),
  setSettings: (settings) =>
    aiApi().setAiSettings?.(settings) ??
    Promise.reject(new Error('the AI settings cannot be saved')),
  onSettingsChanged: (handler) => aiApi().onAiSettingsChanged?.(handler) ?? (() => {}),
  openModelSettings: () =>
    aiApi()
      .openAiModelSettings?.()
      .catch(() => {}) ?? Promise.resolve(),
}

/** A name for an untitled map from the first request: its first line, shortened. */
export function nameFromRequest(text: string): string {
  const line = text.split(/\r?\n/).find((each) => each.trim() !== '') ?? ''
  const clean = line.replace(/\s+/g, ' ').trim()
  return clean.length > 40 ? `${clean.slice(0, 40).trimEnd()}…` : clean
}

interface ToolActivity {
  name: string
  summary: string
  /** still executing: rendered as a running row, replaced in place when the tool finishes */
  running?: boolean
  isError?: boolean
  output?: string
}

interface ChatEntry {
  role: 'user' | 'assistant'
  text: string
  streaming?: boolean
  isError?: boolean
  /** the run stopped because its connection cannot go on: rendered as the blocked notice */
  blocked?: BlockedRun
  /** the run failed and this user message was rolled back out of the model context */
  undelivered?: boolean
  /** attachments this message took from the composer (shown read-only; a retry sends them again) */
  attachments?: AttachmentMeta[]
  /** skill chips this user message carried */
  skills?: SkillChipRef[]
  /** skill cards the model proposed in this turn (keys of useSkillProposals) */
  skillProposals?: string[]
  /** the skill text this message's request carried (live only): a retry resends it */
  skillText?: string
  tools?: ToolActivity[]
  /** tokens the provider billed for this reply (absent when unreported) */
  usage?: AiTokenUsageView
  /** a project chat's memory lines for this reply (absent: read from the live tool records) */
  memory?: ProjectMemoryLine[]
  /** a project chat's reply whose tools another editor ran: shown as one line */
  otherEditorTools?: { editor: ProjectEditor; fileRef?: string; count: number }
}

/** A project chat's message as this panel shows it */
function chatEntryOf(entry: ProjectChatEntry & { skillProposals?: string[] }): ChatEntry {
  const skills = entry.role === 'user' ? skillChipRefsOf(entry.skills) : []
  const attachments = storedAttachments(entry.attachments)
  return {
    role: entry.role,
    text: entry.text,
    ...(entry.tools && entry.tools.length > 0
      ? {
          tools: entry.tools.map((tool) => ({
            name: tool.name,
            summary: tool.summary,
            isError: tool.isError,
            output: tool.output ? tool.output.slice(0, TOOL_OUTPUT_MAX_CHARS) : undefined,
          })),
        }
      : {}),
    ...(attachments ? { attachments } : {}),
    ...(skills.length > 0 ? { skills } : {}),
    ...(entry.skillProposals ? { skillProposals: entry.skillProposals } : {}),
    ...(entry.otherEditorTools ? { otherEditorTools: entry.otherEditorTools } : {}),
    memory: entry.memory,
  }
}

/** One AI turn that changed the map, kept as its undo point. */
interface TurnPoint {
  turn: MapTurn
  label: string
  time: string
}

export interface AiPanelProps {
  /** what the AI reads and changes; kept fresh by the app */
  host: MapAiHost
  /** the map's file, null for an untitled map: the chat history is kept per file */
  filePath: string | null
  /** a run asked for from outside the panel */
  request?: MindmapAiRequest | null
  /** a run is starting (any run: typed, retried, queued or requested) */
  onRunStart?: (run: MindmapAiRunStart) => void
  onCollapse: () => void
  /** the map while it can go along as a skill's template (spec 5.7) */
  templateDocument?: TemplateDocument | null
  /** this tab took a request handed over by the template flow: show the panel */
  onSkillHandoff?: () => void
  /**
   * The run a create flow handed to this tab (the create window's request, a
   * template copy's request) ended well: the app saves an untitled map into
   * the panel's project (spec 6)
   */
  onHandedRunDone?: () => void
}

export function AiPanel({
  host,
  filePath,
  request,
  onRunStart,
  onCollapse,
  templateDocument,
  onSkillHandoff,
  onHandedRunDone,
}: AiPanelProps): ReactElement {
  const { lang, t } = useI18n()
  /** the run a create flow handed to this tab, until it ends (spec 6) */
  const handedRunRef = useRef(createHandedRun())
  const onHandedRunDoneRef = useRef(onHandedRunDone)
  onHandedRunDoneRef.current = onHandedRunDone
  const [chat, setChat] = useState<ChatEntry[]>([])
  const [prompt, setPrompt] = useState('')
  const [busy, setBusy] = useState(false)
  /** Claude / Codex connection: live statuses and the connect-card actions */
  const subscription = useSubscriptionConnection()
  /** the shared AI settings as last read; null until the first read answered */
  const [aiSettings, setAiSettings] = useState<AiSettings | null>(null)
  useEffect(() => {
    let alive = true
    const refresh = () => {
      const read = aiApi().getAiSettings?.()
      if (!read) return
      read
        .then((next) => {
          if (alive) setAiSettings(next)
        })
        .catch(() => {
          /* no settings bridge: the gate keeps waiting for the settings */
        })
    }
    refresh()
    const off = aiApi().onAiSettingsChanged?.(refresh)
    window.addEventListener('focus', refresh)
    return () => {
      alive = false
      off?.()
      window.removeEventListener('focus', refresh)
    }
  }, [])
  /** The send gate every editor shares: holds a request made during a status check or in front
      of the first-connection notice, refuses in front of "not connected", and writes this
      panel's settings changes ("continue with …", the acknowledged notice) onto the stored ones. */
  const sendGate = useAiSendGate<{
    text: string
    attachments: AttachmentMeta[] | undefined
    skillUse: SkillUse
  }>({
    settings: aiSettings,
    statuses: subscription.statuses,
    store: MODEL_BRIDGE,
    start: (held) => {
      send(held.text, held.attachments, held.skillUse)
    },
    onSettingsSaved: setAiSettings,
  })
  const sendGateRef = useRef(sendGate)
  sendGateRef.current = sendGate
  /** rate-limit windows the subscription program reported (latest per window) */
  const [subscriptionUsage, setSubscriptionUsage] = useState<AiSubscriptionUsage[]>([])
  /** the last turn's input was cut to fit a limit; shown until dismissed */
  const [inputTruncated, setInputTruncated] = useState(false)
  /** structured cause of the last failed stream */
  const lastStreamErrorRef = useRef<IpcStreamError | null>(null)
  /** messages queued while a reply runs; the pump re-runs them through send on settle */
  const msgQueue = useChatRunQueue<{ atts: AttachmentMeta[]; skillUse: SkillUse }>({
    busy,
    submit: (text, meta) => {
      const loop = loopRef.current
      if (!loop || loop.busy) return false
      // a queued message waits instead of being refused and dropped; in front of "not
      // connected" the queue is paused so it does not start by itself after a sign-in
      if (!sendGateRef.current.admitQueued(() => msgQueueRef.current.setPaused(true))) return false
      return send(text, meta.atts, meta.skillUse)
    },
  })
  const msgQueueRef = useRef(msgQueue)
  msgQueueRef.current = msgQueue
  /** this window's MCP servers (user MCP spec 7.5); the chips name the ones not usable now */
  const mcpWindow = useMcpWindow()
  /** the skills called with `/` or `$`: the list, the chips and the text a request gets */
  const skills = useComposerSkills({
    lang,
    editor: 'mindmap',
    usableMcpServers: mcpWindow.state?.usableServers(),
    // a chip whose skill has a template runs in a new tab (spec 5.7)
    onTemplateSkill: (request) => skillTemplatesRef.current.onTemplateSkill(request),
  })
  const skillsRef = useRef(skills)
  skillsRef.current = skills
  /** the skill cards `propose_skill` shows; nothing is written before their Save */
  const skillCards = useSkillProposals({
    lang,
    // the document goes along as a template while it can be one (spec 5.7)
    templateDocument: templateDocument ?? null,
    persistSaved: (record) => persistMessage('assistant', '', [record]),
  })
  const skillCardsRef = useRef(skillCards)
  skillCardsRef.current = skillCards
  /**
   * The template flow (spec 5.6, 5.7): a chip whose skill has a template runs
   * in a new tab, a template the model used offers its new document, and the
   * request a new tab was opened for runs here once through the send gate.
   */
  const skillTemplates = useSkillTemplates({
    lang,
    editor: 'mindmap',
    cards: skillCards,
    busy,
    send: (text, use) => send(text, undefined, use),
    // a template skill called in a map with content asks where to run
    hasContent: () => host.session() !== null && blankNewMapSheet(host) === null,
    // a template copy that brought the asking document: it goes in as an attachment
    attach: async (paths) => {
      const added = (await aiApi().addAttachmentPaths?.(paths)) ?? null
      mergeAttachments(added)
      return (added?.accepted.length ?? 0) > 0
    },
    onTaken: onSkillHandoff,
    // a template copy's request: the map goes into the project once it ends well
    onHandedRun: ({ preview }) => {
      if (!preview) handedRunRef.current.arm()
    },
    setComposer: setPrompt,
  })
  const skillTemplatesRef = useRef(skillTemplates)
  skillTemplatesRef.current = skillTemplates
  /**
   * Project folders (spec 5): the project chosen under the input, its chat and
   * where messages are recorded. With no project chosen (or no bridge) the
   * panel keeps its per-document chat exactly as before.
   */
  const project = useProjectPanel({
    editor: 'mindmap',
    lang,
    busy,
    loop: () => loopRef.current,
    onOpen: (opened) => openProjectChat(opened),
    onRemoteMessages: (entries, running) =>
      setChat((prev) => placeRemoteEntries(prev, entries.map(chatEntryOf), running)),
    onNewChat: () => newChat(),
    consolidation: async () => {
      const settings = await aiApi().getAiSettings?.()
      if (settings) settingsRef.current = settings
      return settingsRef.current && transportRef.current
        ? { transport: transportRef.current, gate: () => sendGateRef.current.peek() }
        : null
    },
  })
  const projectRef = useRef(project)
  projectRef.current = project
  const projectChat = project.chat
  const projectChatRef = useRef(projectChat)
  projectChatRef.current = projectChat
  /** a project (or earlier document) chat is on screen: the per-document history stays away */
  const projectShownRef = useRef(false)
  /** a reply runs (set at once by `send`, before the state renders) */
  const busyRef = useRef(busy)
  busyRef.current = busy
  /** the turns that changed the map, oldest first: each one can be taken back */
  const [turns, setTurns] = useState<TurnPoint[]>([])
  const [rollbackNote, setRollbackNote] = useState(false)
  const [reverting, setReverting] = useState(false)
  const chatRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const stickToBottomRef = useRef(true)
  const [attachments, setAttachments] = useState<AttachmentMeta[]>([])
  const attachmentsRef = useRef(attachments)
  attachmentsRef.current = attachments
  const sendSeqRef = useRef(0)
  const [attachNotice, setAttachNotice] = useState<string | null>(null)
  const [dragOver, setDragOver] = useState(false)
  /** data-URL previews for image attachments, keyed by path */
  const [attachmentPreviews, setAttachmentPreviews] = useState<Record<string, string>>({})
  const previewRequestedRef = useRef(new Set<string>())
  /** attachments taken by earlier sends: the files skill keeps reading them in later turns */
  const sentAttachmentsRef = useRef<AttachmentMeta[]>([])
  useEffect(() => {
    const wanted = [...attachments, ...chat.flatMap((e) => e.attachments ?? [])]
    const alive = new Set(wanted.map((a) => a.path))
    setAttachmentPreviews((prev) => {
      const stale = Object.keys(prev).filter((path) => !alive.has(path))
      if (stale.length === 0) return prev
      const next = { ...prev }
      for (const path of stale) delete next[path]
      return next
    })
    for (const path of previewRequestedRef.current) {
      if (!alive.has(path)) previewRequestedRef.current.delete(path)
    }
    for (const a of wanted) {
      if (!ATTACHMENT_IMAGE_EXTS.has(a.ext) || previewRequestedRef.current.has(a.path)) continue
      const read = aiApi().readAttachmentImage?.(a.path)
      if (!read) continue
      previewRequestedRef.current.add(a.path)
      void read
        .then((r) => {
          if (!previewRequestedRef.current.has(a.path)) return
          if (r.ok && r.base64 && r.mime) {
            setAttachmentPreviews((prev) => ({
              ...prev,
              [a.path]: `data:${r.mime};base64,${r.base64}`,
            }))
          }
        })
        .catch(() => previewRequestedRef.current.delete(a.path))
    }
  }, [attachments, chat])
  const availableAttachments = (): AttachmentMeta[] => {
    const seen = new Set<string>()
    return [...sentAttachmentsRef.current, ...attachmentsRef.current].filter((a) => {
      if (seen.has(a.path)) return false
      seen.add(a.path)
      return true
    })
  }
  const showAttachNotice = (lines: string[]) => {
    if (lines.length === 0) return
    setAttachNotice(lines.join('; '))
    window.setTimeout(() => setAttachNotice(null), 5000)
  }
  /** files accepted by the main process join the composer (the ref at once, for a send in the same tick) */
  const mergeAttachments = (result: AttachmentAddResult | null) => {
    if (!result) return
    if (result.accepted.length > 0) {
      const seen = new Set(attachmentsRef.current.map((a) => a.path))
      const next = [...attachmentsRef.current, ...result.accepted.filter((a) => !seen.has(a.path))]
      attachmentsRef.current = next
      setAttachments(next)
    }
    showAttachNotice(result.rejected)
  }
  const pickAttachments = async () => {
    const pick = aiApi().pickAttachments
    if (pick) mergeAttachments(await pick())
  }
  const addPaths = async (paths: string[]) => {
    const add = aiApi().addAttachmentPaths
    if (add && paths.length > 0) mergeAttachments(await add(paths))
  }
  /** Drive files the person ticked: attached like files from this PC, notes beside them */
  const attachFromDrive = async ({ paths, notes }: DriveAttachPicked) => {
    const added = paths.length > 0 ? await aiApi().addAttachmentPaths?.(paths) : null
    mergeAttachments({
      accepted: added?.accepted ?? [],
      rejected: [...(added?.rejected ?? []), ...notes],
    })
  }

  /** The `@` document list in the input attaches through the same route as the buttons */
  const docMention: AiComposerDocs = {
    lang,
    ...docMentionActions({
      lang,
      add: async (paths) => (await aiApi().addAttachmentPaths?.(paths)) ?? null,
      merge: mergeAttachments,
    }),
    attachments,
  }

  const onDrop = async (e: React.DragEvent) => {
    e.preventDefault()
    e.stopPropagation()
    setDragOver(false)
    const pathOf = aiApi().getPathForFile
    if (!pathOf) return
    await addPaths(Array.from(e.dataTransfer.files).map(pathOf).filter(Boolean))
  }
  /** pasted files with a local path go the usual way; pictures without one (screenshots) go to a temporary file first */
  const onPasteFiles = async (files: File[]) => {
    const api = aiApi()
    const paths: string[] = []
    for (const f of files) {
      const path = api.getPathForFile?.(f) ?? ''
      if (path) {
        paths.push(path)
        continue
      }
      const ext = PASTE_MIME_EXT[f.type] ?? f.name.split('.').pop()?.toLowerCase() ?? 'bin'
      if (api.addPastedImage) mergeAttachments(await api.addPastedImage(await f.arrayBuffer(), ext))
    }
    await addPaths(paths)
  }
  const removeAttachment = (path: string) => {
    const next = attachmentsRef.current.filter((a) => a.path !== path)
    attachmentsRef.current = next
    setAttachments(next)
  }
  /** picture attachments go to the model as pictures (5 MB each, a limited number per message) */
  const collectImages = async (atts: AttachmentMeta[]): Promise<AgentImage[]> => {
    const imageAtts = atts.filter((a) => ATTACHMENT_IMAGE_EXTS.has(a.ext))
    const images: AgentImage[] = []
    const failures: string[] = []
    const read = aiApi().readAttachmentImage
    for (const att of imageAtts.slice(0, MAX_IMAGES_PER_MESSAGE)) {
      const result = read ? await read(att.path) : { ok: false as const }
      if (result.ok && result.base64 && result.mime) {
        images.push({ base64: result.base64, mime: result.mime })
      } else {
        failures.push(result.error ?? t('aiImageReadFail', { name: att.name }))
      }
    }
    if (imageAtts.length > MAX_IMAGES_PER_MESSAGE) {
      failures.push(t('aiTooManyImages', { max: MAX_IMAGES_PER_MESSAGE }))
    }
    showAttachNotice(failures)
    return images
  }
  const {
    width: panelWidth,
    resizing,
    startResize: baseStartResize,
  } = useAiPanelResize({
    storageKey: PANEL_WIDTH_KEY,
  })
  // Persist the final pointer width synchronously on pointerup so rapid drags
  // (including synthetic pointermove+pointerup in tests) store the moved width.
  const startResize = (e: ReactPointerEvent<HTMLDivElement>): void => {
    let lastWidth = panelWidth
    const onMove = (ev: PointerEvent): void => {
      lastWidth = clampAiPanelWidth(aiPanelWidthAtPointer(ev.clientX))
    }
    const onUp = (): void => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('pointercancel', onUp)
      saveAiPanelWidth(PANEL_WIDTH_KEY, lastWidth)
    }
    baseStartResize(e)
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
    window.addEventListener('pointercancel', onUp)
  }
  const asideRef = useRef<HTMLElement>(null)
  const mountedRef = useRef(true)

  useEffect(() => {
    const dock = asideRef.current?.closest('.ai-dock') as HTMLElement | null
    dock?.style.setProperty('--ai-panel-width', `${panelWidth}px`)
  }, [panelWidth])

  const settingsRef = useRef<AiSettings | null>(null)
  /** whether generate_image can run, as the main process answers (refreshed on mount and window focus) */
  const imageGenAvailableRef = useRef(false)
  useEffect(() => {
    let alive = true
    const refresh = () => {
      // tests render the panel without a full preload bridge: a missing call must not take it down
      Promise.resolve()
        .then(() => window.mindmapApi.aiToolCapabilities())
        .then((capabilities) => {
          if (alive)
            imageGenAvailableRef.current = capabilities?.imageGeneration?.available === true
        })
        .catch(() => {
          if (alive) imageGenAvailableRef.current = false
        })
    }
    refresh()
    window.addEventListener('focus', refresh)
    return () => {
      alive = false
      window.removeEventListener('focus', refresh)
    }
  }, [])
  const langRef = useRef(lang)
  langRef.current = lang
  const hostRef = useRef(host)
  hostRef.current = host
  const onRunStartRef = useRef(onRunStart)
  onRunStartRef.current = onRunStart
  const filePathRef = useRef(filePath)
  /** the instruction of the run in flight: labels its undo point, and the header retry sends it again */
  const runInstructionRef = useRef('')
  /** the skills of the last send: a retry sends the same skill text */
  const lastSkillUseRef = useRef<SkillUse>(NO_SKILL_USE)
  /** the undo point of the run in flight */
  const turnRef = useRef<MapTurn | null>(null)
  /** an untitled map was already given a name from a request */
  const namedRef = useRef(false)
  /** tool activity of the whole run, for the saved transcript */
  const runToolsRef = useRef<ToolActivity[]>([])
  /** tokens billed so far in the run in flight (summed across turns) */
  const runUsageRef = useRef<AiTokenUsageView | undefined>(undefined)
  /** tokens billed across the panel's session (the composer chip) */
  const [sessionUsage, setSessionUsage] = useState<AiTokenUsageView | undefined>(undefined)
  const chatIdsRef = useRef<{ projectId: string; chatId: string } | null>(null)
  /** messages sent before resolveChat answered, written once the chat id is known */
  const pendingPersistRef = useRef<
    Array<{
      role: 'user' | 'assistant'
      text: string
      tools?: ToolActivity[]
      attachments?: AttachmentMeta[]
      skillChips?: SkillChipRef[]
    }>
  >([])

  const patchLast = (patch: Partial<ChatEntry> | ((last: ChatEntry) => Partial<ChatEntry>)) => {
    setChat((prev) => {
      const next = [...prev]
      const last = next[next.length - 1]
      if (!last || last.role !== 'assistant') return prev
      next[next.length - 1] = { ...last, ...(typeof patch === 'function' ? patch(last) : patch) }
      return next
    })
  }

  const persistMessage = (
    role: 'user' | 'assistant',
    text: string,
    tools?: ToolActivity[],
    atts?: AttachmentMeta[],
    skillChips?: SkillChipRef[],
  ) => {
    // a project chat records the message in the project folder (spec 5.3)
    if (
      projectChatRef.current.persist({
        role,
        text,
        ...(tools && tools.length > 0 ? { tools } : {}),
        ...(atts && atts.length > 0 ? { attachments: atts } : {}),
        ...(skillChips && skillChips.length > 0 ? { skills: skillChips } : {}),
      })
    )
      return
    persistDocumentMessage(role, text, tools, atts, skillChips)
  }

  /** the per-document chat store, as before project folders */
  const persistDocumentMessage = (
    role: 'user' | 'assistant',
    text: string,
    tools?: ToolActivity[],
    atts?: AttachmentMeta[],
    skillChips?: SkillChipRef[],
  ) => {
    const ids = chatIdsRef.current
    if (!window.projectApi) return
    if (!ids) {
      pendingPersistRef.current.push({ role, text, tools, attachments: atts, skillChips })
      return
    }
    void window.projectApi
      .appendChat({
        projectId: ids.projectId,
        chatId: ids.chatId,
        role,
        text,
        ...(tools && tools.length > 0 ? { tools } : {}),
        ...(atts && atts.length > 0 ? { attachments: atts } : {}),
        ...(skillChips && skillChips.length > 0 ? { skills: skillChips } : {}),
      })
      .catch(() => {
        /* the transcript is a convenience: failures are silent */
      })
  }

  // The loop is built once; every value that changes goes through a ref
  const transportRef = useRef<ReturnType<typeof createElectronTransport> | null>(null)
  if (!transportRef.current) {
    transportRef.current = createElectronTransport(() => settingsRef.current!, {
      getLang: () => langRef.current,
      onStreamError: (error) => {
        lastStreamErrorRef.current = error
      },
      onSubscriptionUsage: (usage) =>
        setSubscriptionUsage((prev) => mergeSubscriptionUsage(prev, usage)),
      onInputTruncated: () => setInputTruncated(true),
    })
  }

  const loopRef = useRef<AgentLoop<MapTurn> | null>(null)
  if (!loopRef.current) {
    loopRef.current = new AgentLoop<MapTurn>({
      transport: transportRef.current,
      // a local model that reported no tool support answers in text only
      toolsAllowed: () =>
        settingsRef.current ? localModelCapabilities(settingsRef.current).tools !== false : true,
      skill: composeWithDrive('mindmap+search', '', () => loopRef.current?.messages ?? [], [
        createMindmapSkill({
          host: () => hostRef.current,
          turn: () => turnRef.current,
          imageGenAvailable: () => imageGenAvailableRef.current,
          // the model names an attachment; only files the panel shows can be found
          attachmentPath: (name) =>
            availableAttachments().find((attachment) => attachment.name === name)?.path ?? null,
          attachmentNames: () =>
            availableAttachments()
              .filter((attachment) => ATTACHMENT_IMAGE_EXTS.has(attachment.ext))
              .map((attachment) => attachment.name),
        }),
        createSearchSkill(),
        createFilesSkill(availableAttachments),
        // the person's skills: use_skill, read_skill_file, propose_skill (app-run tools)
        ...panelUserSkills({
          editor: 'mindmap',
          lang: () => langRef.current,
          messages: () => loopRef.current?.messages ?? [],
          // a template skill the model used offers its new document (spec 5.7)
          onUsed: (skill) => skillTemplatesRef.current.onUsed(skill),
          // use_skill names the MCP servers it expects that are not usable now (spec 8)
          mcpServerUsable: (name) => windowMcpUsableServers().has(name),
          onProposal: (proposal) => {
            skillCardsRef.current.add(proposal)
            patchLast((last) => ({
              skillProposals: [...(last.skillProposals ?? []), proposal.key],
            }))
          },
        }),
        // the chosen project: its context and the app-run project tools (adds nothing without one)
        ...panelProjectSkill({ run: projectChat.run, lang: () => langRef.current }),
      ]),
      // the run's one undo point: the loop hands it back with the first tool that changed the map
      captureSnapshot: () => (turnRef.current ??= new MapTurn()),
      systemSuffix: () => aiLangDirective(langRef.current),
      events: {
        onText: (text) => patchLast({ text }),
        onToolStart: (call) => {
          patchLast((last) => ({
            tools: [
              ...(last.tools ?? []),
              { name: call.name, summary: toolStepLabel(call.name), running: true },
            ],
          }))
        },
        onToolExecuted: ({ call, execution, snapshotBefore }) => {
          if (snapshotBefore !== undefined) {
            const label = runInstructionRef.current.slice(0, 40)
            const time = new Date().toLocaleTimeString([], {
              hour: '2-digit',
              minute: '2-digit',
            })
            setTurns((prev) =>
              [...prev, { turn: snapshotBefore, label, time }].slice(-MAX_TURNS_KEPT),
            )
          }
          const activity: ToolActivity = {
            name: call.name,
            summary: execution.summary,
            isError: execution.isError,
            output: execution.output?.slice(0, TOOL_OUTPUT_MAX_CHARS),
          }
          runToolsRef.current.push(activity)
          patchLast((last) => {
            // the running row pushed by onToolStart is swapped out (a call that never ran has none)
            const tools = [...(last.tools ?? [])]
            if (tools.at(-1)?.running) tools.pop()
            return { tools: [...tools, activity] }
          })
        },
        onTurnEnd: () => {
          patchLast({ streaming: false })
          setChat((prev) => [...prev, { role: 'assistant', text: '', streaming: true }])
        },
        onUsage: (usage) => {
          runUsageRef.current = addTokenUsage(runUsageRef.current, usage)
          setSessionUsage((prev) => addTokenUsage(prev, usage))
          patchLast({ usage: runUsageRef.current })
        },
        onDone: ({ text, cancelled, turnLimit, truncated }) => {
          const base = turnLimit
            ? [text, tGlobal('aiTurnLimit')].filter(Boolean).join('\n\n')
            : text || (cancelled ? tGlobal('aiStopped') : '')
          const final = truncated
            ? [base, tGlobal('aiTruncatedNote')].filter(Boolean).join('\n\n')
            : base
          patchLast((last) => ({
            streaming: false,
            text: final || (last.tools?.length ? last.text : tGlobal('aiNoReply')),
            tools: last.tools?.filter((tl) => !tl.running),
          }))
          persistMessage('assistant', final, runToolsRef.current)
          projectRef.current.finishSend()
          turnRef.current = null
          setBusy(false)
          // a handed-over run that ended well: the map goes into the project
          if (handedRunRef.current.settle(!cancelled)) onHandedRunDoneRef.current?.()
        },
        onError: (error) => {
          // a connection that cannot go on gets the blocked notice (with "continue with …") instead of an error line
          const blocked = blockedRunFor(error, lastStreamErrorRef.current)
          // the next queued message would only meet the same block
          if (blocked) msgQueueRef.current.hold()
          // once a tool ran the message was delivered; a later turn failing is not a send failure
          const undelivered = runToolsRef.current.length === 0
          setChat((prev) => {
            const next = [...prev]
            for (let i = undelivered ? next.length - 1 : -1; i >= 0; i--) {
              const entry = next[i]!
              if (entry.role === 'user') {
                next[i] = { ...entry, undelivered: true }
                break
              }
            }
            const last = next.at(-1)
            if (last?.role === 'assistant') {
              next[next.length - 1] = {
                ...last,
                streaming: false,
                text: error,
                isError: true,
                ...(blocked ? { blocked } : {}),
                tools: last.tools?.filter((tl) => !tl.running),
              }
            }
            return next
          })
          projectRef.current.finishSend()
          turnRef.current = null
          setBusy(false)
          // a failed make writes nothing: the map stays untitled
          handedRunRef.current.settle(false)
        },
      },
    })
  }

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      loopRef.current?.cancel()
    }
  }, [])

  // ── the transcript: bound to the file, the earlier conversation restored ──
  /** the per-document chat: bound to the file once, then its stored messages shown */
  const loadDocumentChat = (): void => {
    const api = window.projectApi
    if (!api) return
    const known = chatIdsRef.current
    const resolved = known
      ? Promise.resolve(known)
      : api
          .resolveChat({
            filePath: filePathRef.current ?? null,
            tempChatId: `unsaved-${Date.now()}`,
          })
          .then((ids) => {
            chatIdsRef.current = ids
            for (const msg of pendingPersistRef.current.splice(0)) {
              persistDocumentMessage(msg.role, msg.text, msg.tools, msg.attachments, msg.skillChips)
            }
            return ids
          })
    void resolved
      .then((ids) => api.loadChat({ projectId: ids.projectId, chatId: ids.chatId, limit: 200 }))
      .then((stored) => {
        // a project chat took the panel meanwhile: it keeps it
        if (stored.length === 0 || projectShownRef.current) return
        // skill cards come back closed; a saved card's record is not part of the conversation
        const msgs = skillCardsRef.current.restore(stored)
        let applied = false
        const restoredAtts = (m: (typeof msgs)[number]): AttachmentMeta[] | undefined =>
          m.attachments
            ?.filter((a) => a.path)
            .map((a) => ({
              name: a.name,
              path: a.path ?? '',
              ext: a.ext ?? '',
              sizeBytes: a.sizeBytes ?? 0,
            }))
        setChat((prev) => {
          // a message sent while the history was loading wins over the history
          if (prev.length > 0) return prev
          applied = true
          return msgs.map((m) => ({
            role: m.role,
            text: m.text,
            tools: m.tools?.map((tool) => ({
              name: tool.name,
              summary: tool.summary,
              isError: tool.isError,
              output: tool.output ? tool.output.slice(0, TOOL_OUTPUT_MAX_CHARS) : undefined,
            })),
            attachments: restoredAtts(m),
            ...(m.role === 'user' && skillChipRefsOf(m.skills).length > 0
              ? { skills: skillChipRefsOf(m.skills) }
              : {}),
            ...(m.skillProposals ? { skillProposals: m.skillProposals } : {}),
          }))
        })
        // the next request re-reads the current text of the skills this conversation used
        if (applied) {
          skillsRef.current.restoreHistory(
            msgs.map((m) => (m.role === 'user' ? skillChipRefsOf(m.skills) : undefined)),
          )
        }
        if (applied && !loopRef.current?.busy) {
          // a reopened conversation starts with no MCP choices of another chat (user MCP spec 7.6)
          windowMcpState()?.newConversation()
          loopRef.current?.restore(msgs.map((m) => ({ role: m.role, text: m.text })))
          const seen = new Set(sentAttachmentsRef.current.map((a) => a.path))
          for (const a of msgs.flatMap((m) => restoredAtts(m) ?? [])) {
            if (seen.has(a.path)) continue
            seen.add(a.path)
            sentAttachmentsRef.current.push(a)
          }
        }
      })
      .catch(() => {
        /* a history that cannot be loaded is not shown */
      })
  }
  useEffect(() => {
    loadDocumentChat()
    // once, when the panel opens; a project chosen later swaps the chat itself
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  /** after an untitled map's first save, the unsaved-* history moves to the real path */
  useEffect(() => {
    const previous = filePathRef.current
    filePathRef.current = filePath
    // saved under a new path (first save, save as): a project chat goes on and notes the map (spec 5.3.6)
    if (filePath && filePath !== previous) void projectChatRef.current.documentSaved()
    const ids = chatIdsRef.current
    if (!window.projectApi || !ids || !filePath || !ids.chatId.startsWith('unsaved-')) return
    void window.projectApi
      .rebindChat({ projectId: ids.projectId, tempChatId: ids.chatId, newFilePath: filePath })
      .then((r) => {
        if (r?.chatId) chatIdsRef.current = r
      })
      .catch(() => {
        /* silent */
      })
  }, [filePath])

  useEffect(() => {
    if (stickToBottomRef.current) {
      chatRef.current?.scrollTo?.({ top: chatRef.current.scrollHeight })
    }
  }, [chat, busy])

  const onChatScroll = (): void => {
    const el = chatRef.current
    if (!el) return
    stickToBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48
  }

  /** a request made before this window's project was known: sent once it is */
  const heldUntilReadyRef = useRef<(() => void) | null>(null)

  /** false when nothing was started (empty text, a run already active, or the gate held or refused it) */
  const send = (
    text: string,
    attachmentsOverride?: AttachmentMeta[],
    /** the chosen skills: their text goes to the model, their chips onto the bubble */
    skillUse: SkillUse = NO_SKILL_USE,
  ): boolean => {
    const instruction = text.trim()
    const loop = loopRef.current
    if (!instruction || !loop || loop.busy) return false
    // the window's project is not known yet (the panel just opened): the request waits for it,
    // so it goes to the right chat with the right context (spec 5.2, 6)
    if (projectChatRef.current.available && !projectChatRef.current.ready) {
      heldUntilReadyRef.current = () => {
        send(text, attachmentsOverride, skillUse)
      }
      return false
    }
    // Nothing connected, or the first-connection notice not acknowledged: nothing is sent, the
    // composer keeps the text and the files, and the dock above it says what to do. A request
    // made during a status check or in front of the notice is held and starts by itself.
    if (!sendGate.admit({ text: instruction, attachments: attachmentsOverride, skillUse })) {
      return false
    }
    lastStreamErrorRef.current = null
    setInputTruncated(false)
    setRollbackNote(false)
    // the message takes the composer's attachments: echoed on the bubble, pictures to the model, files via the skill
    const sentAtts = attachmentsOverride ?? attachmentsRef.current
    if (sentAtts.length > 0) {
      const seen = new Set(sentAttachmentsRef.current.map((a) => a.path))
      sentAttachmentsRef.current = [
        ...sentAttachmentsRef.current,
        ...sentAtts.filter((a) => !seen.has(a.path)),
      ]
      if (!attachmentsOverride) {
        attachmentsRef.current = []
        setAttachments([])
      }
    }
    stickToBottomRef.current = true
    runInstructionRef.current = instruction
    turnRef.current = new MapTurn()
    runToolsRef.current = []
    runUsageRef.current = undefined
    // an untitled map takes its tab name from the first request
    if (!namedRef.current && hostRef.current.isUntitled()) {
      const name = nameFromRequest(instruction)
      if (name) {
        namedRef.current = true
        aiApi().setProvisionalTitle?.(name)
      }
    }
    onRunStartRef.current?.({ text: instruction, attachments: sentAtts })
    setChat((prev) => [
      ...prev,
      {
        role: 'user',
        text: instruction,
        attachments: sentAtts.length > 0 ? sentAtts : undefined,
        ...(skillUse.chips.length > 0 ? { skills: skillUse.chips, skillText: skillUse.text } : {}),
      },
      { role: 'assistant', text: '', streaming: true },
    ])
    setPrompt('')
    skillsRef.current.consume(skillUse)
    lastSkillUseRef.current = skillUse
    skillTemplatesRef.current.noteRequest(text)
    setBusy(true)
    busyRef.current = true
    persistMessage('user', instruction, undefined, sentAtts, skillUse.chips)
    // Stop or New chat during the reads before the run bump the sequence; a stale send never starts the loop
    const seq = ++sendSeqRef.current
    void (async () => {
      try {
        const settings = await aiApi().getAiSettings?.()
        if (!settings) throw new Error(tGlobal('aiUnknownError'))
        settingsRef.current = settings
        const images = sentAtts.length > 0 ? await collectImages(sentAtts) : []
        if (!mountedRef.current || seq !== sendSeqRef.current) return
        // the chosen project's context is read now and holds for this request (spec 5.4)
        await projectRef.current.prepareSend()
        if (!mountedRef.current || seq !== sendSeqRef.current) {
          projectRef.current.finishSend()
          return
        }
        // the skill text rides with this request only; the bubble and the record keep the chips
        await loop.run(instruction + skillUse.text, images.length > 0 ? images : undefined)
      } catch (err) {
        projectRef.current.finishSend()
        if (!mountedRef.current || seq !== sendSeqRef.current) return
        patchLast({
          streaming: false,
          text: err instanceof Error ? err.message : String(err),
          isError: true,
        })
        turnRef.current = null
        setBusy(false)
      }
    })()
    return true
  }

  // callbacks that outlive a render (the requested run below) send with the latest gate
  const sendRef = useRef(send)
  sendRef.current = send

  /** a send whose reads before the run are still going: cancelling it drops the empty reply and marks the message undelivered */
  const cancelPendingSend = (): void => {
    sendSeqRef.current++
    setChat((prev) => {
      const last = prev.at(-1)
      if (!last || last.role !== 'assistant' || !last.streaming || last.text) return prev
      const rest = prev.slice(0, -1)
      const user = rest.at(-1)
      if (user?.role === 'user') rest[rest.length - 1] = { ...user, undelivered: true }
      return rest
    })
    turnRef.current = null
    setBusy(false)
  }

  /** Enter while a reply runs: the draft joins the queue above the composer */
  const enqueueDraft = () => {
    const text = prompt.trim()
    if (!text) return
    skills.withSkills(text, (skillUse) => enqueueWith(text, skillUse))
  }
  const enqueueWith = (text: string, skillUse: SkillUse) => {
    skillsRef.current.consume(skillUse)
    // the queued message owns the composer attachments; they go with it when it runs
    const atts = attachmentsRef.current
    if (atts.length > 0) {
      attachmentsRef.current = []
      setAttachments([])
    }
    msgQueue.enqueue(text, { atts, skillUse })
    setPrompt('')
  }

  /** the composer's send: the typed text goes out with the chosen skills */
  const sendDraft = () => {
    const text = prompt.trim()
    if (!text) return
    skills.withSkills(text, (skillUse) => send(text, undefined, skillUse))
  }

  /** the skills a past user message was sent with, for resending it (none for a restored one) */
  const entrySkillUse = (entry: ChatEntry): SkillUse =>
    entry.skills && entry.skillText !== undefined
      ? { text: entry.skillText, chips: entry.skills }
      : NO_SKILL_USE

  const stop = (): void => {
    msgQueue.hold()
    const loop = loopRef.current
    if (loop?.busy) loop.cancel()
    else cancelPendingSend()
  }

  const retry = (): void => {
    send(runInstructionRef.current, [], lastSkillUseRef.current)
  }

  /** "Continue with …" on a blocked run: that provider becomes the selection and the request runs again */
  const continueWith = (provider: AiSubscriptionProviderId): void => {
    // the blocked request again, with the attachments it was sent with
    const last = [...chat].reverse().find((entry) => entry.role === 'user')
    sendGate.continueWith(provider, () => {
      if (last) send(last.text, last.attachments ?? [], entrySkillUse(last))
      else retry()
    })
  }

  // ── project folders (spec 5) ──

  useEffect(() => {
    if (!projectChat.ready) return
    const held = heldUntilReadyRef.current
    heldUntilReadyRef.current = null
    held?.()
  }, [projectChat.ready])

  /** the chat on screen goes: the composer's files, the queue, the loop and the cards start over */
  const resetConversation = (): void => {
    msgQueue.clear()
    sendGate.reset()
    stop()
    loopRef.current?.reset()
    // servers off in this chat and "always allow in this chat" go too (user MCP spec 7.6)
    windowMcpState()?.newConversation()
    setBusy(false)
    busyRef.current = false
    setChat([])
    skills.resetConversation()
    skillCards.reset()
    skillTemplates.reset()
    attachmentsRef.current = []
    setAttachments([])
    setAttachNotice(null)
    sentAttachmentsRef.current = []
  }

  /** "New chat": a new chat of the chosen project, or the fresh start it always was (spec 5.3.7) */
  const newChat = (): void => {
    resetConversation()
    if (projectChatRef.current.projectId) void projectChatRef.current.newChat()
  }

  /** a chat was opened (or the person went back to the document's own): show it, hand it to the loop */
  const openProjectChat = (opened: ProjectChatOpened): void => {
    // a conversation on screen gives way; an empty panel keeps what its composer holds
    if (busy || chat.length > 0) resetConversation()
    else loopRef.current?.reset()
    // another chat opens: no MCP choices of the one before (user MCP spec 7.6)
    windowMcpState()?.newConversation()
    if (opened.kind === 'document') {
      projectShownRef.current = false
      loadDocumentChat()
      return
    }
    projectShownRef.current = true
    // skill cards come back closed; a saved card's record is not part of the conversation
    const entries = skillCardsRef.current.restore(opened.entries)
    const shown = entries.map(chatEntryOf)
    setChat(shown)
    skillsRef.current.restoreHistory(
      entries.map((e) => (e.role === 'user' ? skillChipRefsOf(e.skills) : undefined)),
    )
    // the model gets each message's role and text, as with any chat opened again
    loopRef.current?.restore(entries.map((e) => ({ role: e.role, text: e.text })))
    const seen = new Set<string>()
    sentAttachmentsRef.current = shown
      .flatMap((e) => e.attachments ?? [])
      .filter((a) => !seen.has(a.path) && !!seen.add(a.path))
  }

  // a run asked for from outside: its files and text go into the composer, then the usual send
  const requestNonceRef = useRef(0)
  useEffect(() => {
    if (!request || request.nonce === requestNonceRef.current) return
    requestNonceRef.current = request.nonce
    void (async () => {
      await addPaths([...(request.attachmentPaths ?? [])])
      if (!mountedRef.current) return
      setPrompt(request.text)
      // the create window's request: the map goes into the project once its run ends well
      handedRunRef.current.arm()
      // while a run is active the request waits in the composer; refused or held, it stays there too
      if (!loopRef.current?.busy) sendRef.current(request.text)
    })()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [request])

  // a file link in an answer opens that file in its own tab
  const fileNav = createFileNav((path) => {
    void aiApi().openSourcePath?.(path)
  })

  /** Takes back the turn at `index` and every later one, newest first. */
  const rollback = (index: number): void => {
    if (busy || reverting) return
    const undone = turns.slice(index).reverse()
    setReverting(true)
    void (async () => {
      let complete = true
      for (const point of undone) {
        complete = (await revertTurn(hostRef.current, point.turn)) && complete
      }
      if (!mountedRef.current) return
      setTurns((prev) => prev.slice(0, index))
      setRollbackNote(!complete)
      setReverting(false)
    })()
  }

  const mapIsBlank = chat.length === 0 && blankNewMapSheet(host) !== null

  return (
    <aside
      ref={asideRef}
      className={`copilot${resizing ? ' ai-panel-resizing' : ''}${dragOver ? ' ai-panel-dragover' : ''}`}
      style={{ width: '100%' }}
      dir={isRtlLang(lang) ? 'rtl' : undefined}
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes('Files')) {
          e.preventDefault()
          e.stopPropagation()
          setDragOver(true)
        }
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragOver(false)
      }}
      onDrop={(e) => void onDrop(e)}
    >
      <div
        className="ai-panel-resizer"
        onPointerDown={startResize}
        role="separator"
        aria-orientation="vertical"
        aria-label={aiSubscriptionText(lang, 'aiAssistant')}
      />
      <header className="ai-panel-header">
        <span className="ai-panel-title">
          <AiMark size={22} />
          {aiSubscriptionText(lang, 'aiAssistant')}
        </span>
        <div className="ai-panel-header-actions">
          {project.chatMenu}
          <AiPanelSideButton
            lang={lang}
            onMove={(side) => window.mindmapApi.setAiPanelPrefs({ side })}
          />
          {chat.length > 0 && (
            <button
              type="button"
              className="ai-header-btn"
              onClick={newChat}
              data-tip={t('aiNewChat')}
              aria-label={t('aiNewChat')}
            >
              <IconNewChat size={15} />
            </button>
          )}
          <button
            type="button"
            className="ai-header-btn ai-panel-collapse"
            onClick={onCollapse}
            data-tip={t('aiCollapsePanel')}
            aria-label={t('aiCollapsePanel')}
          >
            <IconSidebarCollapse size={15} />
          </button>
        </div>
      </header>

      <div className="ai-chat" ref={chatRef} onScroll={onChatScroll}>
        {chat.length === 0 && (
          <AiEmptyState
            title={t('aiEmptyTitle')}
            body={t('aiEmptyBody')}
            starters={(mapIsBlank ? STARTERS.slice(0, 1) : STARTERS).map(([label, promptKey]) => ({
              id: label,
              label: t(label),
              prompt: t(promptKey),
            }))}
            onSelectStarter={(text) => {
              setPrompt(text)
              inputRef.current?.focus()
            }}
          />
        )}
        {chat.map((entry, i) => {
          if (entry.role === 'user') {
            return (
              <div key={i} className="ai-msg ai-msg-user">
                <SentSkillChips lang={lang} chips={entry.skills} isAvailable={skills.isAvailable} />
                {entry.attachments && entry.attachments.length > 0 && (
                  <SentAttachments atts={entry.attachments} previews={attachmentPreviews} />
                )}
                <span dir="auto">{entry.text}</span>
                {entry.undelivered && (
                  <div className="ai-msg-undelivered">
                    {t('aiUndelivered')}
                    {!busy && (
                      <button
                        type="button"
                        className="ai-retry-btn"
                        onClick={() =>
                          send(entry.text, entry.attachments ?? [], entrySkillUse(entry))
                        }
                      >
                        {t('aiRetry')}
                      </button>
                    )}
                  </div>
                )}
              </div>
            )
          }
          const hasTools = (entry.tools?.length ?? 0) > 0
          const projectLinesOfReply = project.messageParts(entry)
          if (!entry.text && !entry.streaming && !hasTools && !projectLinesOfReply) return null
          const isLast = i === chat.length - 1
          const nextEntry = chat[i + 1]
          const turnEnded = nextEntry ? nextEntry.role === 'user' : !busy
          const showToolbar = !entry.streaming && turnEnded && !!entry.text && !entry.isError
          return (
            <div
              key={i}
              className={`ai-msg ai-msg-assistant${entry.isError ? ' ai-msg-error' : ''}${entry.streaming ? ' ai-msg-streaming' : ''}`}
            >
              {entry.blocked ? (
                <AiBlockedNotice
                  kind={entry.blocked.kind}
                  provider={entry.blocked.provider}
                  resetsAt={entry.blocked.resetsAt}
                  message={entry.text}
                  settings={aiSettings ?? {}}
                  // only the run that just stopped offers "continue with …": it reruns the last request
                  statuses={isLast && !busy ? subscription.statuses : {}}
                  lang={lang}
                  onContinueWith={continueWith}
                />
              ) : (
                entry.text && (
                  <div dir="auto">
                    <Markdown text={entry.text} navs={[fileNav]} />
                  </div>
                )
              )}
              {hasTools && <AiToolStepList tools={entry.tools!} lang={lang} />}
              {projectLinesOfReply}
              <SkillUsedNotes tools={entry.tools} />
              {entry.skillProposals?.map((key) => skillCards.render(key))}
              {entry.usage && (
                <div className="ai-message-usage">
                  <AiUsageChip usage={entry.usage} lang={lang} />
                </div>
              )}
              <AiReplyProgress reply={entry} thinking={t('aiThinking')} working={t('aiWorking')} />
              {showToolbar && (
                <AiReplyToolbar
                  copyLabel={t('aiCopyReplyTitle')}
                  onCopy={() => void navigator.clipboard?.writeText(entry.text)}
                  regenerateLabel={t('aiRegenerateTitle')}
                  onRegenerate={isLast && !busy && runInstructionRef.current ? retry : undefined}
                />
              )}
            </div>
          )
        })}
        {skillTemplates.notes}
        {/* an MCP tool waiting for the person's yes (user MCP spec 7.4) */}
        <McpPermissionCard lang={lang} />
      </div>

      {(turns.length > 0 || rollbackNote) && (
        <div className="ai-versions" data-ai-turns={turns.length}>
          <div className="ai-versions-title">
            <IconClock size={12} />
            {t('aiTurnsTitle')}
          </div>
          {rollbackNote && <div className="ai-versions-note">{t('aiRollbackIncomplete')}</div>}
          {turns.map((point, i) => (
            <div key={i} className="ai-version-row">
              <span className="ai-version-label" data-tip={point.label}>
                <span className="ai-version-time">{point.time}</span>
                {point.label}
              </span>
              <button
                type="button"
                className="ai-version-rollback"
                data-action="ai-turn-undo"
                disabled={busy || reverting}
                onClick={() => rollback(i)}
              >
                {t('aiRollback')}
              </button>
            </div>
          ))}
        </div>
      )}

      {(sendGate.connectChoice || sendGate.noticeDue) && (
        <div className="ai-composer">
          {sendGate.connectChoice ? (
            <AiConnectPrompt
              choice={sendGate.connectChoice}
              statuses={subscription.statuses}
              lang={lang}
              disabled={subscription.busy}
              attention={sendGate.connectAttention}
              onOpenSettings={() =>
                void aiApi()
                  .openAiModelSettings?.()
                  .catch(() => {})
              }
              onInstall={subscription.install}
              onUpdate={subscription.update}
              onCancelLogin={subscription.cancelLogin}
              onLogin={subscription.login}
              onRecheck={subscription.recheck}
              onAcceptMetered={subscription.acceptMetered}
              onOpenInstallHelp={subscription.openInstallHelp}
            />
          ) : (
            <AiFirstConnectionNotice
              lang={lang}
              codexKeepsHistory
              onAcknowledge={sendGate.acknowledgeNotice}
            />
          )}
        </div>
      )}
      <div className="ai-composer">
        <ComposerAttachments
          atts={attachments}
          previews={attachmentPreviews}
          removeLabel={t('aiRemoveAttachmentTitle')}
          onRemove={removeAttachment}
        />
        {attachNotice && <div className="ai-attach-notice">{attachNotice}</div>}
        {inputTruncated && (
          <AiInputTruncatedNotice lang={lang} onDismiss={() => setInputTruncated(false)} />
        )}
        {aiSettings !== null && localModelCapabilities(aiSettings).tools === false && (
          <AiToolsUnsupportedNotice lang={lang} />
        )}
        {project.hint}
        {project.notices}
        {/* Above the input card, not inside its footer: the reset time is long and
            would otherwise squeeze the attach/send buttons in a narrow panel. */}
        <AiSubscriptionUsageLine usage={subscriptionUsage} lang={lang} />
        <AiComposer
          queueStrip={
            <AiQueueStrip
              items={msgQueue.queued}
              labels={AI_QUEUE_LABELS[lang]}
              onUpdate={msgQueue.update}
              onRemove={msgQueue.remove}
              onClear={msgQueue.clear}
              paused={msgQueue.paused}
              onTogglePause={msgQueue.togglePaused}
              onMove={msgQueue.move}
            />
          }
          onQueue={enqueueDraft}
          queuePlaceholder={AI_QUEUE_LABELS[lang].queuePlaceholder}
          value={prompt}
          busy={busy}
          placeholder={t('aiComposerPlaceholder')}
          hintIdle={t('aiHintIdle')}
          hintBusy={t('aiHintBusy')}
          sendLabel={t('aiSend')}
          stopLabel={t('aiStop')}
          iconOnly
          sendIconEnabled={<img src={sendEnterOn} alt="" aria-hidden />}
          sendIconDisabled={<img src={sendEnterOff} alt="" aria-hidden />}
          stopIcon={<img src={sendStop} alt="" aria-hidden />}
          textareaRef={inputRef}
          onChange={setPrompt}
          onSend={sendDraft}
          onStop={stop}
          skills={skills.composer}
          docs={docMention}
          onPasteFiles={(files) => void onPasteFiles(files)}
          footerBelow={project.picker ?? undefined}
          footerStart={
            <>
              <AiModelPicker
                bridge={MODEL_BRIDGE}
                lang={lang}
                subscriptionStatuses={subscription.statuses}
                onRefreshSubscriptions={subscription.refresh}
              />
              {sessionUsage && <AiUsageChip usage={sessionUsage} session lang={lang} />}
              <button
                type="button"
                className="ai-attach-btn"
                onClick={() => void pickAttachments()}
                data-tip={t('aiAttachTitle')}
                aria-label={t('aiAttachTitle')}
              >
                <img src={attachIcon} alt="" aria-hidden />
              </button>
              <DriveAttachButton lang={lang} onPicked={attachFromDrive} />
              <DocAttachButton lang={lang} onPicked={attachFromDrive} />
              <McpServerButton lang={lang} />
            </>
          }
        />
      </div>
    </aside>
  )
}
