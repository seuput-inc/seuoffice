import { expect, it } from 'vitest'
import { pageTools } from '../src/renderer/page-tools'

it('disables page clipboard and disk actions in an embedded editor', () => {
  const tools = pageTools(true, false)
  expect(tools.pageClipboard).toBe(false)
  expect(tools.fileActions).toBe(false)
})

it('preserves desktop commands and the co-editing refusal for file operations', () => {
  expect(pageTools(false, false)).toEqual({ pageClipboard: true, fileActions: true })
  expect(pageTools(true, true)).toEqual({ pageClipboard: false, fileActions: true })
})
