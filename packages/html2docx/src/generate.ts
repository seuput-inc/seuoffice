import { Packer, type Document } from 'docx'
import { html, type Images } from './generate/binding'

export async function generateDocx(
  ir: unknown[],
  images: Images,
  options: { naturalTableWidth?: boolean } = {},
) {
  return Packer.toBuffer(html<Document>('document', { ir, options }, images))
}
