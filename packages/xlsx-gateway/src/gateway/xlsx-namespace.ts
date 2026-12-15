import { callGateway } from './gateway-wasm'
/// The relationship id an element carries (`r:id`), or undefined when it has
/// none. `precedingXml` is the part up to the element: the start tags of its
/// ancestors, where the prefix is declared.
///
/// The attribute is read by its qualified name, whatever the quotes and the
/// space around `=`, and one attribute at a time, so text inside another
/// attribute's value is not taken for it. The prefix is the one the part binds
/// to the relationships namespace: `r` by convention, but any name is legal,
/// and `xr:id` (a revision id) is not a relationship. A prefix bound to that
/// namespace anywhere in scope counts, and so does an `r` nobody declares:
/// what cannot be told is read as a relationship, because the callers treat
/// one as "this is not data of this workbook".
export function relationshipIdOf(startTag: string, precedingXml: string): string | undefined {
  return callGateway<string | null>('relationshipId', [startTag, precedingXml]) ?? undefined
}

export function normalizeOoxmlPartPrefix(rawXml: string): string {
  return callGateway('normalize', [rawXml])
}
