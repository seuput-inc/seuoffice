/**
 * Plain text of a chapter in reading order, for attachments and the MCP
 * `read` tool, made by the Rust engine (crates/epub-engine `text`). Headings
 * are prefixed with `#` by level, blocks are separated by a blank line, `br`
 * is a line break and table cells are tab-separated. A chapter that is not
 * well-formed XML is read with an HTML parser instead (a host step).
 */
import { callEpub } from './engine'

export function extractChapterText(source: string): string {
  return callEpub<string>('extractChapterText', [source])
}
