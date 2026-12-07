import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

const SRC_DIR = join(import.meta.dirname, '..', 'src')
const RAW_COLOR = /#[0-9a-fA-F]{3,8}\b|\b(?:rgb|rgba|hsl|hsla)\(/
const TOKEN_DEF = /^\s*--[\w-]+:/
const COMMENT_LINE = /^\s*(\/\*|\*)/

describe('shared CSS layers & theme tokens', () => {
  it.each(['ai-panel.css', 'ribbon-base.css', 'dialogs.css'])(
    '%s uses design tokens exclusively (zero raw color literals)',
    (file) => {
      const css = readFileSync(join(SRC_DIR, file), 'utf8')
      const violations: string[] = []
      css.split('\n').forEach((line, index) => {
        if (TOKEN_DEF.test(line) || COMMENT_LINE.test(line)) return
        if (RAW_COLOR.test(line)) violations.push(`${file}:${index + 1}: ${line.trim()}`)
      })
      expect(violations).toEqual([])
    },
  )

  it('defines every new chrome token in light, dark, and prefers-color-scheme: dark blocks', () => {
    const tokensCss = readFileSync(join(SRC_DIR, 'tokens.css'), 'utf8')
    const requiredTokens = [
      '--on-accent',
      '--focus-ring',
      '--focus-ring-blue',
      '--shimmer-base',
      '--shimmer-hi',
      '--shadow-soft',
      '--shadow-modal',
      '--scroll-thumb',
      '--toast-bg',
      '--toast-ink',
      '--toast-error-bg',
      '--toast-ok',
      '--shadow-toast',
    ]

    for (const token of requiredTokens) {
      const matches = tokensCss.match(new RegExp(`^\\s*${token}:`, 'gm')) ?? []
      expect(matches.length, `Token ${token} must be defined in all 3 theme blocks`).toBe(3)
    }
  })
})
