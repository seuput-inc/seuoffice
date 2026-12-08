import {
  createSearchSkill as createSharedSearchSkill,
  type AgentSkill,
} from '@seuoffice/agent-core'
import { t } from '../i18n/locale'

/** Web-search AgentSkill (same main-process source as docs/sheets/slides web_search). */
export function createSearchSkill(): AgentSkill {
  return createSharedSearchSkill({
    webSearch: (query, maxResults) => window.mindmapApi.webSearch(query, maxResults),
    readUrl: (url, offset) => window.mindmapApi.readUrl(url, offset),
    labels: {
      webSearchPending: () => t('aiToolWebSearch'),
      webSearchDone: (query, count) => t('aiToolWebSearchDone', { query, count }),
      readUrlPending: () => t('aiToolReadUrl'),
      readUrlDone: (host, chars) => t('aiToolReadUrlDone', { host, chars }),
    },
  })
}
