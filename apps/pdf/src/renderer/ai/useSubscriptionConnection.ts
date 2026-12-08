/**
 * The AI panel's side of the subscription connection. The state machine and
 * the cards' actions are shared by every editor (`@seuoffice/ui`); this file
 * only names the bridge this window exposes. The `attemptSubscription` helper
 * stays here for the PDF screens that call the bridge directly.
 *
 * Every call is allowed to fail: the main-process handlers are registered by
 * another module of the app (the docs main) and do not exist in a standalone
 * pdf window.
 */
import type { AiProviderChoice } from '@seuoffice/ai-provider/browser'
import type { Lang } from '@seuoffice/i18n'
import {
  useSubscriptionConnection as useSharedSubscriptionConnection,
  type AiModelPickerBridge,
  type SubscriptionConnection,
} from '@seuoffice/ui'
import type { SubscriptionApi } from '../../shared/subscription-api'

export type { SubscriptionConnection }

/** Shared AI model/settings bridge for PDF dialogs and cards. */
export const PDF_AI_SETTINGS_BRIDGE: AiModelPickerBridge = {
  getSettings: () => window.pdfApi.getAiSettings(),
  setSettings: (settings) => window.pdfApi.setAiSettings(settings),
  onSettingsChanged: (handler) => window.pdfApi.onAiSettingsChanged(handler),
  openModelSettings: () => window.pdfApi.openAiModelSettings().catch(() => {}),
}

/** Shared prop bundle for `<AiConnectPrompt>` across PDF dialogs and cards. */
export function pdfConnectPromptProps(
  choice: AiProviderChoice,
  connection: SubscriptionConnection,
  lang: Lang,
  attention: number,
) {
  return {
    choice,
    statuses: connection.statuses,
    lang,
    disabled: connection.busy,
    attention,
    onOpenSettings: () => {
      void window.pdfApi.openAiModelSettings().catch(() => {})
    },
    onInstall: connection.install,
    onUpdate: connection.update,
    onCancelLogin: connection.cancelLogin,
    onLogin: connection.login,
    onRecheck: connection.recheck,
    onAcceptMetered: connection.acceptMetered,
    onOpenInstallHelp: connection.openInstallHelp,
  }
}

/** the answer of an API call, or null when there is no API, no handler, or the call failed */
export async function attemptSubscription<T>(
  call: (api: SubscriptionApi) => Promise<T>,
): Promise<T | null> {
  const api = window.pdfApi?.subscription
  if (!api) return null
  try {
    return await call(api)
  } catch {
    return null
  }
}

export function useSubscriptionConnection(): SubscriptionConnection {
  return useSharedSubscriptionConnection({
    api: () => window.pdfApi?.subscription,
    help: 'api',
    checkOnMount: true,
  })
}
