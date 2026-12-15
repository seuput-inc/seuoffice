import { initEngine } from '../../../../packages/engine-wasm/src/index'
import engineUrl from '../../../../crates/target/wasm32-wasip1/release/office_wasm.wasm?url'
import { createRoot } from 'react-dom/client'
import { htmlDir, htmlLang, type Lang } from '@seuoffice/i18n'
import App from './App'
import { LocaleProvider } from './i18n/locale'
import type { UiTheme } from '../shared/ipc'
import '@seuoffice/ui/tokens.css'
import '@seuoffice/ui/ribbon-base.css'
import '@seuoffice/ui/dialogs.css'
import '@seuoffice/ui/image-dialogs.css'
import '@seuoffice/ui/ai-panel.css'
import '@seuoffice/ui/screentip.css'
import '@seuoffice/ui/ai-model-picker.css'
import '@seuoffice/ui/ai-queue-strip.css'
import '@seuoffice/ui/ai-usage.css'
import '@seuoffice/ui/color-picker.css'
import '@seuoffice/ui/dropdown.css'
import '@seuoffice/ui/ribbon-collapse.css'
import '@seuoffice/ui/ribbon-tab-strip.css'
import '@seuoffice/ui/markdown.css'
import '@seuoffice/ui/ai-panel-prefs.css'
import '@seuoffice/ui/ai-scope-quote.css'
import './styles.css'
import { applyAiPanelPrefs, installScreenTips } from '@seuoffice/ui'

installScreenTips()

function applyTheme(theme: UiTheme): void {
  if (theme === 'system') document.documentElement.removeAttribute('data-theme')
  else document.documentElement.setAttribute('data-theme', theme)
}

void (async () => {
  const [, lang, theme] = await Promise.all([
    initEngine(engineUrl),
    window.pdfApi.getLanguage().catch(() => 'en' as const),
    window.pdfApi.getTheme().catch(() => 'light' as const),
  ])
  document.documentElement.lang = htmlLang(lang as Lang)
  document.documentElement.dir = htmlDir(lang)
  applyTheme(theme)
  window.pdfApi.onThemeChanged(applyTheme)
  await window.pdfApi
    ?.getAiPanelPrefs?.()
    .then(applyAiPanelPrefs)
    .catch(() => {})
  window.pdfApi?.onAiPanelPrefsChanged?.(applyAiPanelPrefs)
  createRoot(document.getElementById('root')!).render(
    <LocaleProvider initial={lang}>
      <App />
    </LocaleProvider>,
  )
})()
