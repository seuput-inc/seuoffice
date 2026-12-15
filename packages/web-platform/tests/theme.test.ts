import { afterEach, expect, it } from 'vitest'
import { webTheme } from '../src/theme'

afterEach(() => {
  history.replaceState(null, '', '/')
  localStorage.removeItem('seuoffice.theme')
})

it('defaults to light without a valid choice', () => {
  expect(webTheme()).toBe('light')
  localStorage.setItem('seuoffice.theme', 'unknown')
  history.replaceState(null, '', '/?theme=unknown')
  expect(webTheme()).toBe('light')
})

it.each(['dark', 'system'] as const)('keeps a saved %s choice after a host override', (theme) => {
  localStorage.setItem('seuoffice.theme', theme)
  expect(webTheme()).toBe(theme)
  history.replaceState(null, '', '/?theme=light')
  expect(webTheme()).toBe('light')
  history.replaceState(null, '', '/')
  expect(webTheme()).toBe(theme)
})
