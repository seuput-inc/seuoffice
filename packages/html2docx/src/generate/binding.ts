import '@seuoffice/engine-wasm/node'
import { EngineError } from '@seuoffice/engine-wasm'
import { convertOffice } from '@seuoffice/engine-wasm/converters'
import {
  BookmarkEnd,
  BookmarkStart,
  CheckBox,
  Document,
  ExternalHyperlink,
  Footer,
  Header,
  ImageRun,
  ImportedXmlComponent,
  InternalHyperlink,
  PageBreak,
  Paragraph,
  Tab,
  Table,
  TableCell,
  TableRow,
  TextRun,
} from 'docx'
import { FONT_RULES } from './font-rules'

export type Images = Record<string, Uint8Array>
const rules = FONT_RULES.map(([pattern, name]) => [
  pattern.source.replace(/\\u([0-9a-f]{4})/gi, (_, hex) => String.fromCharCode(parseInt(hex, 16))),
  name,
])
const maxBytes = 8 * 1024 * 1024

// Instantiate only the document primitives emitted by the converter. A reviver
// sees every child before the parent, including the image's host-side bytes.
export function html<T>(op: string, payload: object, images: Images = {}): T {
  const body = JSON.stringify({ op, ...payload, rules, images: Object.keys(images) })
  if (body.length > maxBytes) throw new EngineError('limits_exceeded', 'limits_exceeded')
  const input = new TextEncoder().encode(body)
  if (input.length > maxBytes) throw new EngineError('limits_exceeded', 'limits_exceeded')
  const output = convertOffice('html', input)
  return JSON.parse(new TextDecoder().decode(output), (key, value) => {
    if (value === null && key !== '') return undefined
    const args = value?.options
    switch (value?.$docx) {
      case 'Document':
        return new Document(args)
      case 'Header':
        return new Header(args)
      case 'Footer':
        return new Footer(args)
      case 'Paragraph':
        return new Paragraph(args)
      case 'Table':
        return new Table(args)
      case 'TableRow':
        return new TableRow(args)
      case 'TableCell':
        return new TableCell(args)
      case 'TextRun':
        return new TextRun(args)
      case 'ImageRun': {
        const { shotId, png, ...opts } = args
        const data = png ? new Uint8Array(png) : images[shotId]
        return new ImageRun({ ...opts, data })
      }
      case 'BookmarkStart':
        return new BookmarkStart(args[0], args[1])
      case 'BookmarkEnd':
        return new BookmarkEnd(args)
      case 'ExternalHyperlink':
        return new ExternalHyperlink(args)
      case 'InternalHyperlink':
        return new InternalHyperlink(args)
      case 'PageBreak':
        return new PageBreak()
      case 'Tab':
        return new Tab()
      case 'CheckBox':
        return new CheckBox(args)
      case 'Xml': {
        const xml = new ImportedXmlComponent(args[0], args[1])
        for (const child of args[2]) xml.push(child)
        return xml
      }
      default:
        return value
    }
  })
}
