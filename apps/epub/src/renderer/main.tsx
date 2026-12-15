import { createRoot } from 'react-dom/client'
import { htmlDir, htmlLang, type Lang } from '@seuoffice/i18n'
import { installScreenTips } from '@seuoffice/ui'
import '@seuoffice/ui/tokens.css'
import '@seuoffice/ui/screentip.css'
import '@seuoffice/ui/dropdown.css'
import { initEngine } from '../../../../packages/engine-wasm/src/index'
import engineUrl from '../../../../crates/target/wasm32-wasip1/release/office_wasm.wasm?url'
import { LocaleProvider } from './i18n/locale'
import type { UiTheme } from '../shared/ipc'
import './styles.css'

installScreenTips()

function applyTheme(theme: UiTheme): void {
  if (theme === 'system') document.documentElement.removeAttribute('data-theme')
  else document.documentElement.setAttribute('data-theme', theme)
}

void (async () => {
  const [, lang, theme] = await Promise.all([
    initEngine(engineUrl),
    window.epubApi.getLanguage().catch(() => 'en' as const),
    window.epubApi.getTheme().catch(() => 'light' as const),
  ])
  // The reader can call synchronous engine bindings as soon as it loads.
  const { default: App } = await import('./App')
  document.documentElement.lang = htmlLang(lang as Lang)
  document.documentElement.dir = htmlDir(lang)
  applyTheme(theme)
  window.epubApi.onThemeChanged(applyTheme)
  createRoot(document.getElementById('root')!).render(
    <LocaleProvider initial={lang}>
      <App />
    </LocaleProvider>,
  )
})()
