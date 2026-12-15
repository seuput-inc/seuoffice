import { html } from './binding'
export { FONT_RULES } from './font-rules'

export function mapFont(fontFamily = '', mono = false, text = '') {
  return html<string>('font', { fontFamily, mono, text })
}
export function runFont(fontFamily = '', mono = false, text = '') {
  return html<string | { ascii: string; cs: string; hAnsi: string; eastAsia: string }>('font', {
    fontFamily,
    mono,
    text,
    run: true,
  })
}
