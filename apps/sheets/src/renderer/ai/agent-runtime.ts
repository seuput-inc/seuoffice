/**
 * Lazy-loaded AI agent runtime for Sheets.
 *
 * Isolates AgentLoop, transport, and skill modules out of the initial page
 * bundle so view-only pages and initial workbook opens never download or parse
 * the AI tool stack until a user actually sends an AI prompt or opens a project chat.
 */
import {
  AgentLoop,
  COMPLETED_VIA_TOOLS_TEXT,
  composeWithDrive,
  toolStepLabel,
  windowMcpState,
  windowMcpUsableServers,
  type AgentLoopEvents,
  type IpcStreamError,
} from '@seuoffice/agent-core'
import {
  localModelCapabilities,
  type AiSettings,
  type AiSubscriptionUsage,
} from '@seuoffice/ai-provider/browser'
import { panelProjectSkill, panelUserSkills, type ProjectPanel } from '@seuoffice/ui'
import type { AttachmentMeta } from '../../shared/desktop-api'
import { aiLangDirective, getLang } from '../i18n/locale'
import type { LazyWorkbookState, UniverRuntime } from '../univer-state'
import { aggregateWorkbookRange } from './aggregate-range'
import { createAiDocument } from './create-document'
import { createFilesSkill } from './files-skill'
import { traceWorkbookDependents, traceWorkbookPrecedents } from './formula-audit'
import { createImageSkill } from './image-skill'
import { createSearchSkill } from './search-skill'
import { MAX_READ_RANGE_CELLS, type SheetsSkillDeps } from './tools'
import { createElectronTransport } from './transport'
import type { WorkbookReadContext } from './workbook-readers'
import { createWorkbookSkill } from './workbook-skill'

export { COMPLETED_VIA_TOOLS_TEXT, MAX_READ_RANGE_CELLS, toolStepLabel, windowMcpState }

export interface SheetsAgentRuntime {
  readonly transport: ReturnType<typeof createElectronTransport>
  readonly loop: AgentLoop
  readonly resetMcpConversation: () => void
}

export interface SheetsAgentRuntimeDeps {
  readonly getAiSettings: () => AiSettings | null
  readonly onStreamError: (error: IpcStreamError) => void
  readonly onSubscriptionUsage: (usage: AiSubscriptionUsage[]) => void
  readonly onInputTruncated: () => void
  readonly getAvailableAttachments: () => readonly AttachmentMeta[]
  readonly getImageGenOffered: () => boolean
  readonly onSkillTemplateUsed: NonNullable<Parameters<typeof panelUserSkills>[0]['onUsed']>
  readonly onSkillProposal: NonNullable<Parameters<typeof panelUserSkills>[0]['onProposal']>
  readonly projectRun: ProjectPanel['chat']['run']
  readonly readContext: () => WorkbookReadContext
  readonly univerRef: { current: UniverRuntime | null }
  readonly lazyWorkbookRef: { current: LazyWorkbookState | null }
  readonly setMessage: (message: string) => void
  readonly baseSkillDeps: () => Omit<
    SheetsSkillDeps,
    'aggregateRange' | 'tracePrecedents' | 'traceDependents' | 'createDocument'
  >
  readonly events: Omit<AgentLoopEvents<string>, 'onToolStart'> & {
    readonly onToolStart: (call: { name: string }, label: string) => void
  }
}

export function createSheetsAgentRuntime(deps: SheetsAgentRuntimeDeps): SheetsAgentRuntime {
  const transport = createElectronTransport(() => deps.getAiSettings()!, {
    onStreamError: deps.onStreamError,
    onSubscriptionUsage: deps.onSubscriptionUsage,
    onInputTruncated: deps.onInputTruncated,
  })
  const fullSkillDeps = (): SheetsSkillDeps => ({
    ...deps.baseSkillDeps(),
    aggregateRange: (sheetId, bounds) =>
      aggregateWorkbookRange(deps.readContext(), sheetId, bounds),
    tracePrecedents: (sheetId, address) =>
      traceWorkbookPrecedents(deps.readContext(), sheetId, address),
    traceDependents: (sheetId, address) =>
      traceWorkbookDependents(deps.readContext(), sheetId, address),
    createDocument: (request) =>
      createAiDocument(
        { univerRef: deps.univerRef, lazyWorkbookRef: deps.lazyWorkbookRef },
        request,
      ),
  })
  let loop: AgentLoop | null = null
  loop = new AgentLoop({
    transport,
    systemSuffix: aiLangDirective,
    // a local model that reported no tool support answers in text only
    toolsAllowed: () => {
      const settings = deps.getAiSettings()
      return settings ? localModelCapabilities(settings).tools !== false : true
    },
    skill: composeWithDrive('sheets+files', '', () => loop?.messages ?? [], [
      createWorkbookSkill(fullSkillDeps()),
      createFilesSkill(deps.getAvailableAttachments),
      // merge_attached_workbooks (ai/merge-skill.ts) is not offered: it lands sheets in the
      // open workbook with no undo step, so its run could not be held for review
      createSearchSkill(),
      createImageSkill(deps.getImageGenOffered, deps.getAvailableAttachments),
      // the person's skills: use_skill, read_skill_file, propose_skill (app-run tools)
      ...panelUserSkills({
        editor: 'sheets',
        lang: getLang,
        messages: () => loop?.messages ?? [],
        // a template skill the model used offers its new document (spec 5.7)
        onUsed: deps.onSkillTemplateUsed,
        // use_skill names the MCP servers it expects that are not usable now (spec 8)
        mcpServerUsable: (name) => windowMcpUsableServers().has(name),
        onProposal: deps.onSkillProposal,
      }),
      // the chosen project folder: its context and its four app-run tools (spec 5.4, 5.5)
      ...panelProjectSkill({ run: deps.projectRun, lang: getLang }),
    ]),
    events: {
      ...deps.events,
      onToolStart: (call) => deps.events.onToolStart(call, toolStepLabel(call.name)),
    },
  })
  return {
    transport,
    loop,
    resetMcpConversation: () => {
      windowMcpState()?.newConversation()
    },
  }
}

export function createDevWorkbookSkill(
  baseDeps: Omit<
    SheetsSkillDeps,
    'aggregateRange' | 'tracePrecedents' | 'traceDependents' | 'createDocument'
  >,
  readContext: () => WorkbookReadContext,
  univerRef: { current: UniverRuntime | null },
  lazyWorkbookRef: { current: LazyWorkbookState | null },
) {
  return createWorkbookSkill({
    ...baseDeps,
    aggregateRange: (sheetId, bounds) => aggregateWorkbookRange(readContext(), sheetId, bounds),
    tracePrecedents: (sheetId, address) => traceWorkbookPrecedents(readContext(), sheetId, address),
    traceDependents: (sheetId, address) => traceWorkbookDependents(readContext(), sheetId, address),
    createDocument: (request) => createAiDocument({ univerRef, lazyWorkbookRef }, request),
  })
}
