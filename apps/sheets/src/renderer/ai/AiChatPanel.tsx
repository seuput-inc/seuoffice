import React, { useEffect, useRef, useState } from 'react'
import {
  AI_QUEUE_LABELS,
  AiBlockedNotice,
  AiComposer,
  AiConnectPrompt,
  AiEmptyState,
  AiFirstConnectionNotice,
  AiInputTruncatedNotice,
  AiMark,
  AiModelPicker,
  AiQueueStrip,
  AiReplyProgress,
  AiScopeQuote,
  AiSubscriptionUsageLine,
  AiToolStepList,
  AiToolsUnsupportedNotice,
  AiUsageChip,
  ComposerAttachments,
  DocAttachButton,
  DriveAttachButton,
  Markdown,
  McpPermissionCard,
  McpServerButton,
  OfficeAiPanel,
  SentAttachments,
  SentSkillChips,
  SkillUsedNotes,
  createFileNav,
  useAiPanelResize,
  useChatRunQueue,
  useComposerSkills,
  useMcpWindow,
  type AiComposerDocs,
  type AiModelPickerBridge,
  type AiScopeQuoteData,
  type AiSubscriptionCardActions,
  type AiTokenUsageView,
  type ChatRunQueue,
  type DriveAttachPicked,
  type OnTemplateSkill,
  type ProjectChatEntry,
  type ProjectMemoryLine,
  type SkillChipRef,
  type SkillUse,
} from '@seuoffice/ui'
import { IconClose } from '@seuoffice/ui/icons'
import type {
  AiProviderChoice,
  AiSettings,
  AiSubscriptionProviderId,
  AiSubscriptionStatuses,
  AiSubscriptionUsage,
} from '@seuoffice/ai-provider/browser'
import { localModelCapabilities } from '@seuoffice/ai-provider/browser'
import type { AiBlockedRun } from './subscription-state'
import type { ChangePlan } from '@seuoffice/xlsx-gateway/domain/workbook.types'
import { proposalPreview, type TurnProposal } from './turn-proposal'
import { ATTACHMENT_IMAGE_EXTS, type AttachmentMeta } from '../../shared/desktop-api'
import { useI18n, type TFunc } from '../i18n/locale'
import { SHEET_NAV_SCHEME } from './sheet-nav'
import sendEnterOn from '../assets/send-enter-on.png'
import sendEnterOff from '../assets/send-enter-off.png'
import sendStop from '../assets/send-stop.png'
import attachIcon from '../assets/attach-icon.png'

/** Clipboard bitmap MIME → attachment extension (matches the main process's
 * ATTACHMENT_IMAGE_EXTS) */
const PASTE_MIME_EXT: Record<string, string> = {
  'image/png': 'png',
  'image/jpeg': 'jpg',
  'image/gif': 'gif',
  'image/webp': 'webp',
}

/** Name the scope the way the user thinks of it: by column header when the
 *  selection covers whole columns, by range only when it cannot be named. */
export function scopeLabel(range: string, columns: readonly string[] | null, t: TFunc): string {
  if (columns?.length === 1) return t('aiScopeColumn', { name: columns[0] ?? '' })
  if (columns && columns.length > 1) {
    return t('aiScopeColumns', { names: columns.join(', '), count: columns.length })
  }
  return t('aiScopeRange', { range })
}

/** Resizable panel width: persisted, clamped to min/max, drives the .sheet-body grid column via --copilot-width */
const PANEL_WIDTH_KEY = 'sheets-ai-panel-width'

export interface AiToolChip {
  readonly summary: string
  readonly isError: boolean
  /** still executing: rendered as a spinner chip, replaced in place when the tool finishes */
  readonly running?: boolean
  /** Tool name (title tooltip) */
  readonly name?: string
  /** Tool output (truncated UI-side); when present the row expands to details */
  readonly output?: string
}

/** what a queued message carries until it runs */
interface QueuedMeta {
  readonly atts: readonly AttachmentMeta[]
  readonly skillUse: SkillUse
}

export interface AiChatMessage {
  readonly role: 'user' | 'assistant'
  readonly text: string
  readonly tools: readonly AiToolChip[]
  readonly streaming?: boolean | undefined
  readonly isError?: boolean | undefined
  /** the run failed and this user message was rolled back out of the model context */
  readonly undelivered?: boolean | undefined
  /** this user message was written to the project-store chat log (Retry re-persists when it wasn't) */
  readonly persisted?: boolean | undefined
  /** the run stopped because its connection cannot go on — render the blocked notice */
  readonly blocked?: AiBlockedRun | undefined
  /** Set when this message reflects an auto-applied plan; renders an inline [Undo] button. */
  readonly autoApplied?: { readonly opCount: number; readonly undoSteps: number } | undefined
  /** attachments consumed from the composer by this user message (read-only echo chips) */
  readonly attachments?: readonly AttachmentMeta[] | undefined
  /** the range this user message targeted, frozen at send */
  readonly scope?: AiScopeQuoteData | undefined
  /** skill chips this user message carried */
  readonly skills?: readonly SkillChipRef[] | undefined
  /** skill cards the model proposed in this turn (keys the app's useSkillProposals renders) */
  readonly skillProposals?: readonly string[] | undefined
  /** tokens the provider billed for this reply, summed across its turns (absent when unreported) */
  readonly usage?: AiTokenUsageView | undefined
  /** memory lines a reopened project chat gave this message */
  readonly memory?: readonly ProjectMemoryLine[] | undefined
  /** tools another editor ran for this message (a reopened project chat) */
  readonly otherEditorTools?: ProjectChatEntry['otherEditorTools'] | undefined
}

/** The project folder parts of the panel (built in App.tsx with `useProjectPanel` of @seuoffice/ui) */
export interface AiPanelProject {
  /** the chat menu beside the title; null without a chosen project */
  readonly chatMenu: React.ReactNode
  /** the project chip under the input */
  readonly picker: React.ReactNode
  /** "this workbook is in the '…' project folder [Use]" above the composer */
  readonly hint: React.ReactNode
  /** unwritable, context and problem notices above the composer */
  readonly notices: React.ReactNode
  /** the other-editor summary and memory lines of one message */
  readonly messageParts: (message: AiChatMessage) => React.ReactNode
}

const MODEL_BRIDGE: AiModelPickerBridge = {
  getSettings: () => window.desktopApi.getAiSettings(),
  setSettings: (settings) => window.desktopApi.setAiSettings(settings),
  onSettingsChanged: (handler) => window.desktopApi.onAiSettingsChanged(handler),
  openModelSettings: () => window.desktopApi.openAiModelSettings().catch(() => {}),
}

/** The subscription connection as the panel shows it (built in App.tsx) */
export interface AiPanelSubscription {
  /** null until the settings are read */
  readonly settings: AiSettings | null
  readonly statuses: AiSubscriptionStatuses
  /** what the connect prompt shows; null while nothing asks to connect */
  readonly connectChoice: Extract<AiProviderChoice, { connected: false }> | null
  /** counts the sends the connect prompt answered: each one scrolls it into view */
  readonly connectAttention: number
  /** a subscription is about to be used for the first time: its notice is shown */
  readonly noticeDue: boolean
  /** whether a queued message may start now; pauses the queue in front of "not connected" */
  readonly admitQueued: (pauseQueue: () => void) => boolean
  /** a connect action is in flight */
  readonly busy: boolean
  /** the connect cards' buttons */
  readonly actions: AiSubscriptionCardActions
  /** look again without a card asking for it (both providers when none is named) */
  readonly refresh: (providers?: AiSubscriptionProviderId[]) => void
  /** rate-limit windows the subscription provider reported on its latest turn */
  readonly usage: readonly AiSubscriptionUsage[]
  /** the input of the current run was cut to fit a limit */
  readonly inputTruncated: boolean
  readonly onDismissTruncated: () => void
  /** the first-connection notice was acknowledged */
  readonly onAcknowledgeNotice: () => void
  /** "continue with <provider>" on the blocked reply at this chat index */
  readonly onContinueWith: (provider: AiSubscriptionProviderId, replyIndex: number) => void
}

/** a blocked notice drawn before the settings are read offers no metered connection */
const NO_METERED_ACCEPTED: Pick<AiSettings, 'meteredAccepted'> = {}
/** an older blocked reply offers no connection to continue on */
const NO_STATUSES: AiSubscriptionStatuses = {}

/** The held AI proposal of the last run: its change card and the person's two answers. */
export interface AiProposalPanel {
  readonly proposal: TurnProposal
  /** an Accept is re-applying the plans: both buttons wait */
  readonly settling: boolean
  readonly onAccept: () => void
  readonly onReject: () => void
}

export function AiChatPanel({
  isOpen,
  focusRequest = 0,
  hideRail = false,
  hasContent,
  chat,
  historicChat = [],
  renderSkillCard,
  skillNotes,
  onTemplateSkill,
  attachments,
  attachNotice,
  onPickAttachments,
  onDrivePicked,
  docMention,
  onAddAttachmentPaths,
  onAddPastedImage,
  onRemoveAttachment,
  onSendQueued,
  prompt,
  preview,
  proposalPanel,
  aiBusy,
  sessionUsage,
  subscription,
  onPromptChange,
  onSend,
  onStop,
  onNewChat,
  onUndo,
  scopeRange,
  scopeColumns,
  scopeLocked,
  onScopeDismiss,
  onCitation,
  onExpand,
  onCollapse,
  project,
}: {
  readonly isOpen: boolean
  /** An explicit AI action focuses the composer, including when already open. */
  readonly focusRequest?: number | undefined
  /** true suppresses even the collapsed rail (the "show the AI sidebar" setting is off) */
  readonly hideRail?: boolean
  /** the workbook has cells with content — empty workbooks get "build me a sheet" copy instead */
  readonly hasContent: boolean
  readonly chat: readonly AiChatMessage[]
  readonly historicChat?: readonly AiChatMessage[]
  /** the skill card for a key a chat message carries */
  readonly renderSkillCard?: ((key: string) => React.ReactNode) | undefined
  /** the template flow's lines and its preview card, after the chat's messages */
  readonly skillNotes?: React.ReactNode
  /** a chip whose skill has a template runs in a new tab (spec 5.7) */
  readonly onTemplateSkill?: OnTemplateSkill | undefined
  /// Chat attachments (chips + 📎 button + drag onto the panel), same structure
  /// as the docs/slides AI panels.
  readonly attachments: readonly AttachmentMeta[]
  readonly attachNotice: string | null
  readonly onPickAttachments: () => void
  /** Drive files the person ticked in the attach-from-Drive window; absent: no Drive button */
  readonly onDrivePicked?: ((picked: DriveAttachPicked) => void | Promise<void>) | undefined
  /** the `@` document list in the input; absent: no list */
  readonly docMention?: AiComposerDocs | undefined
  readonly onAddAttachmentPaths: (paths: readonly string[]) => void
  /// Clipboard-pasted bitmaps (screenshots etc. without a local path): bytes +
  /// extension
  readonly onAddPastedImage: (data: ArrayBuffer, ext: string) => void
  readonly onRemoveAttachment: (path: string) => void
  readonly prompt: string
  readonly preview: ChangePlan | null
  /** a run's edits held for review; absent: none are held */
  readonly proposalPanel?: AiProposalPanel | undefined
  readonly aiBusy: boolean
  /** tokens billed across the session, shown beside the composer */
  readonly sessionUsage?: AiTokenUsageView | undefined
  readonly subscription: AiPanelSubscription
  readonly onPromptChange: (prompt: string) => void
  /** Send the composer text, or the given instruction when provided (used by the
   *  failed-run Retry, which also resends the message's original attachments;
   *  retryIndex is the failed bubble's chat index so the send replaces it in place) */
  readonly onSend: (
    instruction?: string,
    attachments?: readonly AttachmentMeta[],
    retryIndex?: number,
    /** the skills chosen in the composer, and a call once the request is admitted */
    skillUse?: SkillUse,
    onAdmitted?: () => void,
  ) => void
  /** a queued message is ready to run: return false to keep it queued (panel busy some other way) */
  readonly onSendQueued?: (
    instruction: string,
    attachments: readonly AttachmentMeta[],
    skillUse: SkillUse,
  ) => boolean
  readonly onStop: () => void
  readonly onNewChat: () => void
  readonly onUndo: (steps: number) => void
  /** A1 notation of the selected range or explicitly requested single cell;
   *  dismissing the chip clears it until the next selection or explicit request. */
  readonly scopeRange: string | null
  /** header names when the scope covers whole columns; they label the chip in
   *  place of the range */
  readonly scopeColumns: readonly string[] | null
  /** the range belongs to a run in flight: it is what that run targets, so it
   *  is shown without the dismiss control */
  readonly scopeLocked: boolean
  readonly onScopeDismiss: () => void
  /** citation link in an answer ([B12](sheetnav://B12)) */
  readonly onCitation: (href: string) => void
  readonly onExpand: () => void
  readonly onCollapse: () => void
  /** the project folder parts; absent: the panel shows none */
  readonly project?: AiPanelProject | undefined
}): React.JSX.Element {
  const { t, lang } = useI18n()
  // A reply that stopped because its connection cannot go on: the queue is paused, so the next
  // message does not run into the same wall. Declared ahead of the queue so that it runs before
  // the queue's own settle pump when both land in one commit.
  const msgQueueRef = useRef<ChatRunQueue<QueuedMeta> | null>(null)
  const lastEntry = chat.at(-1)
  const lastReplyBlocked = lastEntry?.role === 'assistant' && lastEntry.blocked !== undefined
  useEffect(() => {
    if (lastReplyBlocked) msgQueueRef.current?.hold()
  }, [lastReplyBlocked])
  const subscriptionRef = useRef(subscription)
  subscriptionRef.current = subscription
  /** messages queued while a reply runs; the pump re-sends them through onSend on settle */
  const msgQueue = useChatRunQueue<QueuedMeta>({
    busy: aiBusy,
    submit: (text, { atts, skillUse }) => {
      // nothing can run right now: the message stays queued, and in front of "not connected"
      // the queue is paused so it does not start by itself after a sign-in
      const admitted = subscriptionRef.current.admitQueued(() =>
        msgQueueRef.current?.setPaused(true),
      )
      return admitted ? (onSendQueued?.(text, atts, skillUse) ?? false) : false
    },
  })
  msgQueueRef.current = msgQueue
  /** the skills called with `/` or `$` (sheets: `$` only at the start, so $A$1 stays typing) */
  /** this window's MCP servers (user MCP spec 7.5); the chips name the ones not usable now */
  const mcpWindow = useMcpWindow()
  const skills = useComposerSkills({
    lang,
    editor: 'sheets',
    dollarAtStartOnly: true,
    onTemplateSkill,
    usableMcpServers: mcpWindow.state?.usableServers(),
  })
  const skillsRef = useRef(skills)
  skillsRef.current = skills
  // the next request re-reads the current text of the skills the reopened conversation used
  useEffect(() => {
    skillsRef.current.restoreHistory(
      historicChat.map((m) => (m.role === 'user' ? m.skills : undefined)),
    )
  }, [historicChat])
  const chatRef = useRef<HTMLDivElement | null>(null)
  const inputRef = useRef<HTMLTextAreaElement | null>(null)
  useEffect(() => {
    if (!isOpen || !focusRequest) return
    // Let the context menu finish closing before moving focus out of the grid.
    const frame = requestAnimationFrame(() => inputRef.current?.focus())
    return () => cancelAnimationFrame(frame)
  }, [isOpen, focusRequest])
  const stickToBottomRef = useRef(true)
  const [dragOver, setDragOver] = useState(false)
  const asideRef = useRef<HTMLElement | null>(null)
  const {
    width: panelWidth,
    resizing,
    startResize,
  } = useAiPanelResize({
    storageKey: PANEL_WIDTH_KEY,
    onWidthChange: (width) => {
      const area = asideRef.current?.closest('.sheet-body') as HTMLElement | null
      area?.style.setProperty('--copilot-width', `${width}px`)
    },
  })
  useEffect(() => {
    if (!isOpen) return
    const area = asideRef.current?.closest('.sheet-body') as HTMLElement | null
    area?.style.setProperty('--copilot-width', `${panelWidth}px`)
  }, [isOpen, panelWidth])
  /** data-URL previews for image attachments, keyed by path (composer thumbnails) */
  const [attachmentPreviews, setAttachmentPreviews] = useState<Record<string, string>>({})
  /** image paths with a read already issued — one readAttachmentImage per attach, even while pending */
  const previewRequestedRef = useRef(new Set<string>())
  useEffect(() => {
    // previews cover the composer plus every image echoed on a sent/history message
    // (history chips re-read the file by its stored path; a deleted file keeps the placeholder)
    const wanted = [
      ...attachments,
      ...chat.flatMap((m) => m.attachments ?? []),
      ...historicChat.flatMap((m) => m.attachments ?? []),
    ]
    const alive = new Set(wanted.map((a) => a.path))
    // drop previews (and request markers) of removed attachments, so memory is reclaimed and a re-attach re-reads
    setAttachmentPreviews((prev) => {
      const stale = Object.keys(prev).filter((p) => !alive.has(p))
      if (stale.length === 0) return prev
      const next = { ...prev }
      for (const p of stale) delete next[p]
      return next
    })
    for (const p of previewRequestedRef.current) {
      if (!alive.has(p)) previewRequestedRef.current.delete(p)
    }
    for (const a of wanted) {
      if (!ATTACHMENT_IMAGE_EXTS.has(a.ext) || previewRequestedRef.current.has(a.path)) continue
      previewRequestedRef.current.add(a.path)
      void window.desktopApi
        .readAttachmentImage(a.path)
        .then((r) => {
          if (!previewRequestedRef.current.has(a.path)) return // removed while the read was in flight
          if (r.ok && r.base64 && r.mime) {
            setAttachmentPreviews((prev) => ({
              ...prev,
              [a.path]: `data:${r.mime};base64,${r.base64}`,
            }))
          }
        })
        .catch(() => {
          // A rejected read (bridge error, teardown race) must not leave the
          // path marked requested forever — that would permanently skip the
          // thumbnail with no retry. Clear it so the next effect run retries.
          previewRequestedRef.current.delete(a.path)
        })
    }
  }, [attachments, chat, historicChat])
  // follow the stream, but stop yanking once the user scrolls up to read
  useEffect(() => {
    if (stickToBottomRef.current) {
      chatRef.current?.scrollTo({ top: chatRef.current.scrollHeight })
    }
  }, [chat, preview, proposalPanel?.proposal])

  const onChatScroll = (): void => {
    const el = chatRef.current
    if (!el) return
    stickToBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48
  }

  if (!isOpen) {
    // the sidebar setting is off: nothing to show until an explicit AI action opens the panel
    if (hideRail) return <></>
    return (
      <aside className="copilot collapsed">
        <button
          className="expand-copilot"
          onClick={onExpand}
          data-tip={t('aiOpenAssistant')}
          aria-label={t('aiOpenAssistant')}
        >
          <AiMark size={22} />
        </button>
      </aside>
    )
  }

  const proposal = proposalPanel?.proposal
  // a held proposal blocks the next request until the person answers it
  const canSend = prompt.trim().length > 0 && !aiBusy && proposal?.kind !== 'pending'

  /** [B12](sheetnav://B12) links in answers jump the grid to the cited range */
  const citationNav = { scheme: SHEET_NAV_SCHEME, onNavigate: onCitation }
  // [name](filenav:///abs/path) citations open the cited file in its own app
  const fileNav = createFileNav((path) => {
    void window.desktopApi.openSourcePath(path)
  })

  const send = (): void => {
    if (!canSend) return
    stickToBottomRef.current = true
    // while nothing can run the send is answered by the connect prompt or the first-use
    // notice instead (see the send gate in App.tsx); the draft stays in the composer
    skills.withSkills(prompt.trim(), (skillUse) =>
      onSend(undefined, undefined, undefined, skillUse, () => skillsRef.current.consume(skillUse)),
    )
  }

  /** Enter while a reply runs: the draft joins the queue above the composer */
  const enqueueDraft = (): void => {
    const text = prompt.trim()
    if (!text) return
    skills.withSkills(text, (skillUse) => enqueueWith(text, skillUse))
  }
  const enqueueWith = (text: string, skillUse: SkillUse): void => {
    skillsRef.current.consume(skillUse)
    // the queued message owns the composer attachments; the pump hands them to onSend
    const atts = attachments
    for (const a of atts) onRemoveAttachment(a.path)
    msgQueue.enqueue(text, { atts, skillUse })
    onPromptChange('')
  }

  const onDrop = (e: React.DragEvent): void => {
    e.preventDefault()
    e.stopPropagation()
    setDragOver(false)
    const paths = Array.from(e.dataTransfer.files)
      .map((f) => window.desktopApi.getPathForFile(f))
      .filter(Boolean)
    if (paths.length > 0) onAddAttachmentPaths(paths)
  }

  /** Files pasted into the input: ones with a local path go the regular
   * attachment route; pure bitmaps like screenshots are persisted by the host */
  const onPasteFiles = (files: File[]): void => {
    const paths: string[] = []
    for (const f of files) {
      const p = window.desktopApi.getPathForFile(f)
      if (p) {
        paths.push(p)
        continue
      }
      const ext = PASTE_MIME_EXT[f.type] ?? f.name.split('.').pop()?.toLowerCase() ?? 'bin'
      void f.arrayBuffer().then((buf) => onAddPastedImage(buf, ext))
    }
    if (paths.length > 0) onAddAttachmentPaths(paths)
  }

  const toStepItems = (tools: readonly AiToolChip[]) =>
    tools.map((tool) => ({ ...tool, name: tool.name ?? '' }))

  const renderUserMeta = (entry: AiChatMessage) => (
    <>
      {entry.scope && <AiScopeQuote scope={entry.scope} />}
      <SentSkillChips lang={lang} chips={entry.skills} isAvailable={skills.isAvailable} />
      {entry.attachments && entry.attachments.length > 0 && (
        <SentAttachments atts={entry.attachments} previews={attachmentPreviews} />
      )}
    </>
  )
  const renderAssistantMeta = (entry: AiChatMessage) => (
    <>
      {entry.tools.length > 0 && <AiToolStepList tools={toStepItems(entry.tools)} lang={lang} />}
      <SkillUsedNotes tools={entry.tools} />
      {project?.messageParts(entry)}
      {entry.skillProposals?.map((key) => renderSkillCard?.(key))}
    </>
  )

  return (
    <OfficeAiPanel
      lang={lang}
      asideRef={asideRef}
      dragOver={dragOver}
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
      onDrop={onDrop}
      resizing={resizing}
      onStartResize={startResize}
      chatMenu={project?.chatMenu}
      onMoveSide={(side) => window.desktopApi.setAiPanelPrefs({ side })}
      showNewChat={chat.length > 0 || historicChat.length > 0}
      newChatLabel={t('aiNewChat')}
      onNewChat={() => {
        msgQueue.clear()
        skills.resetConversation()
        onNewChat()
      }}
      collapseLabel={t('aiCollapsePanel')}
      onCollapse={onCollapse}
      logRef={chatRef}
      onLogScroll={onChatScroll}
      composer={
        <>
          {subscription.noticeDue && (
            <AiFirstConnectionNotice
              lang={lang}
              codexKeepsHistory
              onAcknowledge={subscription.onAcknowledgeNotice}
            />
          )}
          {subscription.inputTruncated && (
            <AiInputTruncatedNotice lang={lang} onDismiss={subscription.onDismissTruncated} />
          )}
          {subscription.settings !== null &&
            localModelCapabilities(subscription.settings).tools === false && (
              <AiToolsUnsupportedNotice lang={lang} />
            )}
          {project?.hint}
          {project?.notices}
          {proposal?.kind === 'pending' && (
            <div className="ai-attach-notice">{t('aiProposalPending')}</div>
          )}
          {attachNotice && <div className="ai-attach-notice">{attachNotice}</div>}
          {/* Above the input card, not inside its footer: the reset time is long and
              would otherwise squeeze the attach/send buttons in a narrow panel. */}
          <AiSubscriptionUsageLine usage={subscription.usage} lang={lang} />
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
            header={
              <>
                {scopeRange !== null && (
                  <div className="ai-scope-row">
                    <span
                      className={`ai-scope-hint${scopeLocked ? ' is-locked' : ''}`}
                      data-tip={t('aiScopeRangeTip')}
                    >
                      {scopeLabel(scopeRange, scopeColumns, t)}
                      {!scopeLocked && (
                        <button
                          className="ai-scope-clear"
                          onClick={onScopeDismiss}
                          data-tip={t('aiScopeClearTitle')}
                          aria-label={t('aiScopeClearTitle')}
                        >
                          <IconClose size={12} />
                        </button>
                      )}
                    </span>
                  </div>
                )}
                <ComposerAttachments
                  atts={attachments}
                  previews={attachmentPreviews}
                  onRemove={onRemoveAttachment}
                  removeLabel={t('aiRemoveAttachment')}
                />
              </>
            }
            value={prompt}
            busy={aiBusy}
            placeholder={t(hasContent ? 'aiComposerPlaceholder' : 'aiComposerPlaceholderBuild')}
            hintIdle={t('aiHintIdle')}
            hintBusy={t('aiHintBusy')}
            hintIdleTitle={t('aiHintIdleTitle')}
            sendLabel={t('aiSend')}
            stopLabel={t('aiStop')}
            ariaLabel={t('aiInstructionAria')}
            iconOnly
            sendIconEnabled={<img src={sendEnterOn} alt="" aria-hidden />}
            sendIconDisabled={<img src={sendEnterOff} alt="" aria-hidden />}
            stopIcon={<img src={sendStop} alt="" aria-hidden />}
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
                  className="ai-attach-btn"
                  onClick={onPickAttachments}
                  data-tip={t('aiAttachTitle')}
                  aria-label={t('aiAttachTitle')}
                >
                  <img src={attachIcon} alt="" aria-hidden />
                </button>
                {onDrivePicked && <DriveAttachButton lang={lang} onPicked={onDrivePicked} />}
                {onDrivePicked && <DocAttachButton lang={lang} onPicked={onDrivePicked} />}
                <McpServerButton lang={lang} />
              </>
            }
            footerBelow={project?.picker}
            textareaRef={inputRef}
            onChange={onPromptChange}
            onSend={send}
            skills={skills.composer}
            docs={docMention}
            onStop={() => {
              msgQueue.hold()
              onStop()
            }}
            onPasteFiles={onPasteFiles}
          />
        </>
      }
    >
      {historicChat.length > 0 && (
        <>
          {historicChat.map((entry, i) => (
            <div key={`h${i}`} className={`ai-msg ai-msg-${entry.role} ai-msg-historic`}>
              {entry.role === 'user' && renderUserMeta(entry)}
              {renderAssistantMeta(entry)}
              {entry.text && (
                <div dir="auto">
                  <Markdown text={entry.text} navs={[citationNav, fileNav]} />
                </div>
              )}
            </div>
          ))}
          <div className="ai-history-sep">{t('aiHistorySep')}</div>
        </>
      )}
      {chat.length === 0 && historicChat.length === 0 && !subscription.connectChoice && (
        <AiEmptyState
          title={t(hasContent ? 'aiEmptyTitle' : 'aiEmptyBuildTitle')}
          body={t(hasContent ? 'aiEmptyBodyLine1' : 'aiEmptyBuildBody')}
        />
      )}
      {chat.map((entry, index) => (
        <div
          key={index}
          className={`ai-msg ai-msg-${entry.role}${entry.isError && !entry.blocked ? ' ai-msg-error' : ''}${entry.role === 'assistant' && entry.streaming ? ' ai-msg-streaming' : ''}`}
        >
          {entry.role === 'user' ? (
            <>
              {renderUserMeta(entry)}
              <span dir="auto">{entry.text}</span>
              {entry.undelivered && (
                <div className="ai-msg-undelivered">
                  {t('aiUndelivered')}
                  {!aiBusy && (
                    <button
                      className="ai-retry-btn"
                      onClick={() => onSend(entry.text, entry.attachments ?? [], index)}
                    >
                      {t('aiRetry')}
                    </button>
                  )}
                </div>
              )}
            </>
          ) : (
            <>
              {renderAssistantMeta(entry)}
              {entry.usage && (
                <div className="ai-message-usage">
                  <AiUsageChip usage={entry.usage} lang={lang} />
                </div>
              )}
              {entry.blocked ? (
                <AiBlockedNotice
                  kind={entry.blocked.kind}
                  provider={entry.blocked.provider}
                  resetsAt={entry.blocked.resetsAt}
                  message={entry.text}
                  settings={subscription.settings ?? NO_METERED_ACCEPTED}
                  statuses={
                    index === chat.length - 1 && !aiBusy ? subscription.statuses : NO_STATUSES
                  }
                  lang={lang}
                  onContinueWith={(provider) => subscription.onContinueWith(provider, index)}
                />
              ) : (
                entry.text && (
                  <div dir="auto">
                    <Markdown text={entry.text} navs={[citationNav, fileNav]} />
                  </div>
                )
              )}
              {entry.autoApplied && (
                <div className="ai-auto-applied">
                  <span className="ai-auto-applied-text">
                    {t('aiAutoApplied', { count: entry.autoApplied.opCount })}
                  </span>
                  {(entry.autoApplied.undoSteps ?? 1) > 0 && (
                    <button
                      className="ai-undo-btn"
                      onClick={() => onUndo(Math.max(1, entry.autoApplied?.undoSteps ?? 1))}
                      data-tip={t('aiUndoTitle')}
                    >
                      {t('undo')}
                    </button>
                  )}
                </div>
              )}
              <AiReplyProgress reply={entry} thinking={t('aiThinking')} working={t('aiWorking')} />
            </>
          )}
        </div>
      ))}
      {skillNotes}
      {/* an MCP tool waiting for the person's yes (user MCP spec 7.4) */}
      <McpPermissionCard lang={lang} />

      {preview && <PlanPreview plan={preview} t={t} />}

      {proposalPanel && (proposal?.kind === 'pending' || proposal?.kind === 'stale') && (
        <PlanPreview plan={proposalPreview(proposal.plans)} t={t}>
          {proposal.kind === 'stale' && (
            <div className="change">
              <strong>⚠</strong>
              <span>{t('aiProposalStale')}</span>
            </div>
          )}
          <div className="preview-actions">
            {proposal.kind === 'pending' ? (
              <>
                <button
                  className="ai-undo-btn"
                  disabled={proposalPanel.settling}
                  onClick={proposalPanel.onReject}
                >
                  {t('aiProposalReject')}
                </button>
                <button
                  className="ai-undo-btn"
                  disabled={proposalPanel.settling}
                  onClick={proposalPanel.onAccept}
                >
                  {t('aiProposalAccept')}
                </button>
              </>
            ) : (
              <button className="ai-undo-btn" onClick={proposalPanel.onReject}>
                {t('aiProposalDismiss')}
              </button>
            )}
          </div>
        </PlanPreview>
      )}

      {/* no provider can run: how to connect, in place of an error */}
      {subscription.connectChoice && (
        <AiConnectPrompt
          choice={subscription.connectChoice}
          statuses={subscription.statuses}
          lang={lang}
          disabled={subscription.busy}
          attention={subscription.connectAttention}
          onOpenSettings={() => void window.desktopApi.openAiModelSettings().catch(() => {})}
          {...subscription.actions}
        />
      )}
    </OfficeAiPanel>
  )
}

const MAX_PREVIEW_CELL_ROWS = 50

function formatCell(
  cell: { readonly value: unknown; readonly formula?: string | undefined },
  t: TFunc,
): string {
  if (cell.formula) return cell.formula
  if (cell.value === null) return t('aiCellEmpty')
  return String(cell.value)
}

/** The cell diff, formats, renames and structural changes of one ChangePlan; `children` follow it. */
function PlanPreview({
  plan,
  t,
  children,
}: {
  readonly plan: ChangePlan
  readonly t: TFunc
  readonly children?: React.ReactNode
}): React.JSX.Element {
  return (
    <section className="preview ai-preview-card" aria-label={t('aiPreviewAria')}>
      <h3>{t('aiProposedChanges')}</h3>
      {plan.structuralChanges.map((change, index) => (
        <div className="change" key={`structural-${index}`}>
          <strong>{t('aiChangeStructure')}</strong>
          <span>{change.label}</span>
        </div>
      ))}
      {plan.formatChanges.map((change, index) => (
        <div className="change" key={`format-${index}`}>
          <strong>{t('appFormatMenu')}</strong>
          <span>{change.label}</span>
        </div>
      ))}
      {plan.cellChanges.slice(0, MAX_PREVIEW_CELL_ROWS).map((change) => (
        <div className="change" key={`${change.sheetId}-${change.address}`}>
          <strong>{change.address}</strong>
          <span>
            {formatCell(change.before, t)} → {formatCell(change.after, t)}
          </span>
        </div>
      ))}
      {plan.cellChanges.length > MAX_PREVIEW_CELL_ROWS && (
        <div className="change">
          <strong>…</strong>
          <span>
            {t('aiMoreCells', { count: plan.cellChanges.length - MAX_PREVIEW_CELL_ROWS })}
          </span>
        </div>
      )}
      {plan.sheetRenames.map((rename) => (
        <div className="change" key={rename.sheetId}>
          <strong>{t('appWatchSheet')}</strong>
          <span>
            {rename.before} → {rename.after}
          </span>
        </div>
      ))}
      {plan.warnings.map((warning) => (
        <div className="change" key={warning}>
          <strong>⚠</strong>
          <span>{warning}</span>
        </div>
      ))}
      {children}
    </section>
  )
}
