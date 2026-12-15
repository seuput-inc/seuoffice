export type Theme = 'light' | 'dark' | 'system'

export function isTheme(value: unknown): value is Theme {
  return value === 'light' || value === 'dark' || value === 'system'
}

let override: Theme | undefined

/** A host override belongs to this frame only. Never write it back to the origin. */
export function webTheme(): Theme {
  if (override !== undefined) return override
  const requested = new URLSearchParams(location.search).get('theme')
  if (isTheme(requested)) return requested
  try {
    const saved = localStorage.getItem('seuoffice.theme')
    if (saved === 'dark' || saved === 'system') return saved
  } catch {
    // Storage may be blocked in a third-party frame.
  }
  return 'light'
}

export function applyWebTheme(theme: Theme): void {
  const root = document.documentElement
  if (theme === 'system') delete root.dataset.theme
  else root.dataset.theme = theme
  const scheme = theme === 'system' ? 'light dark' : theme
  root.style.colorScheme = scheme
  const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]')
  if (meta) meta.content = scheme
}

export function setHostTheme(theme: Theme): void {
  override = theme
  applyWebTheme(theme)
}
