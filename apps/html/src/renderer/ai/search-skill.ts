import {
  createSearchSkill as createSharedSearchSkill,
  type AgentSkill,
} from '@seuoffice/agent-core'
import { t } from '../i18n/locale'

/** Web-search AgentSkill backed by the main-process search and URL reader. */
export function createSearchSkill(): AgentSkill {
  return createSharedSearchSkill({
    webSearch: (query, maxResults) => window.htmlApi.webSearch(query, maxResults),
    readUrl: (url, offset) => window.htmlApi.readUrl(url, offset),
    labels: {
      webSearchPending: () => t('aiToolWebSearch'),
      webSearchDone: (query, count) => t('aiToolWebSearchDone', { query, count }),
      readUrlPending: () => t('aiToolReadUrl'),
      readUrlDone: (host, chars) => t('aiToolReadUrlDone', { host, chars }),
    },
  })
}
