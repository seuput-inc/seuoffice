import { describe, expect, it, vi } from 'vitest'
import {
  IMAGE_SEARCH_TOOL,
  READ_URL_TOOL,
  WEB_SEARCH_TOOL,
  createSearchSkill,
  formatReadUrlResult,
  hostOfUrl,
} from '../src/search-skill'

describe('search-skill', () => {
  it('extracts URL hosts and formats read_url pages cleanly', () => {
    expect(hostOfUrl('https://example.com/docs/a')).toBe('example.com')
    expect(hostOfUrl('not a url')).toBe('not a url')

    const text = formatReadUrlResult({
      url: 'https://example.com/page',
      title: 'Example Page',
      text: 'Hello',
      offset: 0,
      totalChars: 100,
      truncated: true,
      nextOffset: 5,
    })
    expect(text).toContain('Example Page — characters 0..5 of 100 (continue with offset=5)')
  })

  it('registers only supplied search tools and handles results, display payloads, and errors', async () => {
    const onWebSearch = vi.fn()
    const skill = createSearchSkill({
      webSearch: async (query) =>
        query === 'fail'
          ? { results: [], method: 'error', error: 'timeout' }
          : {
              results: [{ title: 'Hit 1', url: 'https://a.test', snippet: 'A long snippet here' }],
              answer: '42',
              method: 'ok',
            },
      readUrl: async (url, offset) => ({
        ok: true,
        url,
        title: 'A Test',
        text: 'Body',
        offset,
        totalChars: 4,
        truncated: false,
      }),
      imageSearch: async () => ({
        images: [{ title: 'Cat', imageUrl: 'https://img.test/cat.png', width: 200, height: 100 }],
        method: 'ok',
      }),
      snippetMaxChars: 6,
      emitDisplay: true,
      onWebSearch,
    })

    expect(skill.tools.map((t) => t.name)).toEqual([
      WEB_SEARCH_TOOL,
      READ_URL_TOOL,
      IMAGE_SEARCH_TOOL,
    ])

    const okSearch = await skill.executeTool({
      id: '1',
      name: WEB_SEARCH_TOOL,
      input: { query: 'answer' },
    })
    expect(okSearch.output).toContain('Direct answer: 42')
    expect(okSearch.output).toContain('A long…')
    expect(okSearch.display?.kind).toBe('links')
    expect(onWebSearch).toHaveBeenCalledTimes(1)

    const errSearch = await skill.executeTool({
      id: '2',
      name: WEB_SEARCH_TOOL,
      input: { query: 'fail' },
    })
    expect(errSearch.isError).toBe(true)
    expect(errSearch.output).toContain('timeout')

    const page = await skill.executeTool({
      id: '3',
      name: READ_URL_TOOL,
      input: { url: 'https://a.test/doc' },
    })
    expect(page.output).toContain('A Test — characters 0..4 of 4 (end)')

    const img = await skill.executeTool({
      id: '4',
      name: IMAGE_SEARCH_TOOL,
      input: { query: 'cat' },
    })
    expect(img.output).toContain('Cat [200x100]')
    expect(img.display?.kind).toBe('images')
  })
})
