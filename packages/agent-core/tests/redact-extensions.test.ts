import { describe, expect, it } from 'vitest'
import { formatRedactionRefusal, placeholderSource } from '../src/redact-core'
import { createTextRedactionProjection, dedupeWithheldSpans } from '../src/redact-projection'
import {
  collectRedactedLabels,
  countRedactedNodes,
  isWithheldNode,
  modelTextOfNode,
  withheldLabelOf,
  type WithheldNode,
} from '../src/redact-range'

describe('redact-core additive helpers', () => {
  it('supports forComment option in placeholderSource and formats structured refusals', () => {
    expect(placeholderSource('a*b/c', { forComment: true })).toBe('{{abc}}')
    expect(placeholderSource('a*b/c')).toBe('{{a*b/c}}')

    const refusal = formatRedactionRefusal('edit cell', 'client*phone', {
      where: 'B2',
      forComment: true,
      guidance: 'Leave this cell untouched.',
    })
    expect(refusal).toEqual({
      reason:
        'Refused to edit cell at B2: target contains withheld content ({{clientphone}}). Leave this cell untouched.',
      label: 'client*phone',
      where: 'B2',
    })
  })
})

describe('redact-range tree helpers', () => {
  const doc: WithheldNode = {
    type: 'doc',
    content: [
      {
        type: 'paragraph',
        content: [
          { type: 'text', text: 'Call ' },
          {
            type: 'text',
            text: '555-0199',
            marks: [{ type: { name: 'redaction' }, attrs: { label: 'phone' } }],
          },
        ],
      },
      {
        type: 'paragraph',
        content: [
          {
            type: 'text',
            text: 'secret@example.com',
            marks: [{ type: 'redaction', attrs: { label: 'email' } }],
          },
        ],
      },
    ],
  }

  it('extracts model-facing text, labels, and node counts without leaking raw text', () => {
    expect(modelTextOfNode(doc)).toBe('Call {{phone}}\n{{email}}')
    expect(modelTextOfNode(doc, { maxChars: 10 })).toBe('Call {{pho')
    expect(collectRedactedLabels(doc)).toEqual(['phone', 'email'])
    expect(countRedactedNodes(doc)).toBe(2)

    const marked = doc.content![0]!.content![1]!
    expect(isWithheldNode(marked)).toBe(true)
    expect(withheldLabelOf(marked)).toBe('phone')
  })
})

describe('redact-projection', () => {
  it('dedupes overlapping spans and translates offsets bidirectionally', () => {
    const raw = 'Hello SECRET_VALUE world!'
    const deduped = dedupeWithheldSpans([
      { start: 6, end: 18, label: 'token' },
      { start: 10, end: 15, label: 'inner' },
    ])
    expect(deduped).toHaveLength(1)

    const proj = createTextRedactionProjection(raw, deduped)
    expect(proj.viewText).toBe('Hello {{token}} world!')
    expect(proj.labels).toEqual(['token'])
    expect(proj.toViewOffset(6)).toBe(6)
    expect(proj.toViewOffset(18)).toBe(6)
    expect(proj.toViewOffset(19)).toBe(16)
    expect(proj.toRawOffset(16)).toBe(19)
    expect(proj.projectRange(4, 10)).toEqual({ start: 4, end: 15 })
  })
})
