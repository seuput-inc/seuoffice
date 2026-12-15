type Theme = 'light' | 'dark' | 'system'

/** A host override belongs to this frame only. Never write it back to the origin. */
export function webTheme(): Theme {
  const requested = new URLSearchParams(location.search).get('theme')
  if (requested === 'light' || requested === 'dark' || requested === 'system') return requested
  try {
    const saved = localStorage.getItem('seuoffice.theme')
    if (saved === 'dark' || saved === 'system') return saved
  } catch {
    // Storage may be blocked in a third-party frame.
  }
  return 'light'
}
