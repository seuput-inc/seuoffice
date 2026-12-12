/** Keep a Latin keyboard layout's own mapping. With an IME, the same
 * shortcut can instead arrive as a localized letter or "Process". */
export function shortcutKey(event: KeyboardEvent): string {
  if (!/^[a-z]$/i.test(event.key) && /^Key[A-Z]$/.test(event.code)) {
    return event.code.slice(3).toLowerCase()
  }
  return event.key.toLowerCase()
}

/** Univer's dispatcher matches only the legacy code. Keep the original
 * trusted event (notably its browser paste action) and repair missing codes
 * only on unconsumed grid shortcuts outside composition. */
export function shortcutKeyCode(event: KeyboardEvent): number {
  if (
    event.defaultPrevented ||
    event.isComposing ||
    event.altKey ||
    !(event.ctrlKey || event.metaKey) ||
    (event.keyCode !== 0 && event.keyCode !== 229) ||
    !/^Key[A-Z]$/.test(event.code)
  )
    return event.keyCode
  return shortcutKey(event).toUpperCase().charCodeAt(0)
}

export function normalizeGridShortcut(event: KeyboardEvent): void {
  const code = shortcutKeyCode(event)
  if (code === event.keyCode || !Object.isExtensible(event)) return
  if (Object.getOwnPropertyDescriptor(event, 'keyCode')?.configurable === false) return
  Object.defineProperty(event, 'keyCode', { value: code, configurable: true })
}
