import { expect, it } from 'vitest'
import { runsText } from '../src/tree/inline'

it('joins a surrogate pair split between two runs without replacing either half', () => {
  expect(
    runsText([
      { kind: 'text', text: '\ud83d' },
      { kind: 'text', text: '\udcd6' },
    ]),
  ).toBe('📖')
})

it('preserves lone UTF-16 units alongside literal escapes, math and line breaks', () => {
  expect(
    runsText([
      { kind: 'text', text: 'a\ud800b\\ud800📖' },
      { kind: 'lineBreak' },
      { kind: 'math', latex: '\\alpha\udc00' },
    ]),
  ).toBe('a\ud800b\\ud800📖\n\\alpha\udc00')
})
