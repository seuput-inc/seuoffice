import { html } from './binding'

export function bidiLangOf(lang = '') {
  return html<string>('bidi', { lang })
}
export function eastAsiaLangOf(lang = '', ir: unknown[] = []) {
  return html<string>('east', { lang, ir })
}
