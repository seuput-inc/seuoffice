// Only the desktop owns a page clipboard and can rewrite a file on disk.
// Co-editing intercepts file actions before the write to explain why they are blocked.
export function pageTools(embedded: boolean, coEditing: boolean) {
  return { pageClipboard: !embedded, fileActions: !embedded || coEditing }
}
