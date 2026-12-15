/** XML text helpers: every string that reaches an EPUB file goes through these. */

/**
 * characters XML 1.0 does not allow (C0 controls other than tab / LF / CR,
 * lone surrogates, U+FFFE / U+FFFF). PDF text can carry them; they are dropped.
 */
const NOT_XML_CHAR = /[^\t\n\r\x20-퟿-�\u{10000}-\u{10FFFF}]/gu

export const xmlClean = (s: string): string => s.replace(NOT_XML_CHAR, '')

/** element text */
export const escapeText = (s: string): string =>
  xmlClean(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

/** double-quoted attribute value */
export const escapeAttr = (s: string): string =>
  escapeText(s)
    .replace(/"/g, '&quot;')
    .replace(/[\t\n\r]/g, (c) => `&#${c.charCodeAt(0)};`)

/**
 * canonical BCP 47 tag, or undefined when the input is not one. Accepts the
 * `pt_BR` spelling some UI language codes use.
 */
export function languageTag(tag: string | undefined): string | undefined {
  const trimmed = tag?.trim().replace(/_/g, '-')
  if (!trimmed) return undefined
  try {
    return Intl.getCanonicalLocales(trimmed)[0]
  } catch {
    return undefined
  }
}
