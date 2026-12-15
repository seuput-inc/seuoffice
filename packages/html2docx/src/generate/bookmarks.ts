import { html } from './binding'

export function bookmarkName(id: string) {
  return html<string>('bookmark', { id })
}
