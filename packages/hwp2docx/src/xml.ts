import { HwpConvertError, request } from './package'

// The header inspection API needs only the numbering definitions.
export interface XmlPart {
  headings: { xml: string }
}
export function parseXml(xml: string): XmlPart | null {
  try {
    return { headings: request('numbering', JSON.stringify({ readHeadings: true, xml })) }
  } catch (error) {
    if (error instanceof HwpConvertError && error.code === 'unreadable') return null
    throw error
  }
}
