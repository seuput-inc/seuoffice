interface EditorKey {
  key: string
  code?: string
  ctrlKey?: boolean
  metaKey?: boolean
  isComposing?: boolean
  nativeEvent?: { isComposing?: boolean }
  keyCode?: number
}

// A Korean layout can report a jamo or "Process" even for a command.
// Preserve Latin remappings and never translate plain text input.
function letterCommand(event: EditorKey): boolean {
  return !!(event.ctrlKey || event.metaKey) && /^Key[A-Z]$/.test(event.code ?? '')
}

export function shortcutKey(event: EditorKey): string {
  if (letterCommand(event) && !/^[a-z]$/i.test(event.key)) return event.code!.slice(3).toLowerCase()
  return event.key.toLowerCase()
}

// React exposes composition on the underlying native event. At the edge
// of a composition, 229 can be the only signal left on Enter or Escape.
export function isImeKey(event: EditorKey): boolean {
  return !!(
    event.isComposing ||
    event.nativeEvent?.isComposing ||
    (event.keyCode === 229 && !letterCommand(event))
  )
}
