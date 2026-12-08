import {
  createSearchSkill as createSharedSearchSkill,
  type AgentSkill,
} from '@seuoffice/agent-core'
import { t } from '../i18n/locale'

const EXTRA_PROMPT = [
  '- A skill document the user asked you to use is part of the request: follow its task instructions with the tools you have. This panel cannot run code; if the skill needs scripts, say the agent window can run them.',
  '- Relative links in that document (for example references/…) resolve against its address; read the ones the task needs.',
  '- Cite the address you used. If a page cannot be read, say what failed; never invent its content.',
].join('\n')

export function createSearchSkill(): AgentSkill {
  return createSharedSearchSkill({
    subject: 'workbook',
    attributionRule:
      '- When writing search results into the workbook, you must attribute the data source (load_guide: data-attribution first).',
    extraPrompt: EXTRA_PROMPT,
    webSearch: (query, maxResults) => window.desktopApi.webSearch(query, maxResults),
    readUrl: (url, offset) => window.desktopApi.readUrl(url, offset),
    labels: {
      webSearchPending: () => t('aiToolWebSearch'),
      webSearchDone: (query, count) => t('aiToolWebSearchDone', { query, count }),
      readUrlPending: () => t('aiToolReadUrl'),
      readUrlDone: (host, chars) => t('aiToolReadUrlDone', { host, chars }),
    },
  })
}
