import { callGateway } from './gateway-wasm'
/// ECMA-376 Part 1 §22.4.2.4: characters illegal in XML (and CR, which XML
/// parsers would fold into LF) are stored in cell text as `_xHHHH_`; a
/// literal `_x` that would read as an escape is itself written `_x005F_x…`.
/// Formula text never carries these escapes.

export function decodeXlsxEscapes(text: string): string {
  return text.includes('_x') ? callGateway('decodeEscapes', [text]) : text
}

export function encodeXlsxEscapes(text: string): string {
  return callGateway('encodeEscapes', [text])
}

/// Single-pass decode of the XML named entities plus numeric character
/// references (&#dd; / &#xhh;), which some producers use for non-ASCII text.
export function decodeXmlText(input: string): string {
  return input.includes('&') ? callGateway('decodeXml', [input]) : input
}
