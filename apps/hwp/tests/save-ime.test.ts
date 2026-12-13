// @vitest-environment jsdom
import { expect, it } from 'vitest'
import { watchSaveKey } from '../src/web/save-key'

it('saves the committed syllable once when the IME also forwards Ctrl+S after composition', async () => {
  const frame = document.createElement('iframe')
  document.body.append(frame)
  const doc = frame.contentDocument!
  const field = doc.createElement('textarea')
  doc.body.append(field)
  let committed = ''
  const saved: string[] = []
  watchSaveKey(() => saved.push(committed))
  field.addEventListener('compositionend', (event) => {
    committed = event.data
  })
  const press = (key: string, keyCode: number, isComposing = false) => {
    const event = new KeyboardEvent('keydown', {
      key,
      code: 'KeyS',
      ctrlKey: true,
      keyCode,
      isComposing,
      bubbles: true,
      cancelable: true,
    })
    expect(field.dispatchEvent(event)).toBe(false)
  }
  field.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }))
  press('Process', 229, true)
  expect(saved).toEqual([])
  field.dispatchEvent(new CompositionEvent('compositionend', { data: '한', bubbles: true }))
  press('s', 83)
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(saved).toEqual(['한'])
  field.dispatchEvent(new KeyboardEvent('keyup', { code: 'KeyS', bubbles: true }))
  field.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }))
  press('ㄴ', 229)
  expect(saved).toEqual(['한'])
  field.dispatchEvent(new CompositionEvent('compositionend', { data: '글', bubbles: true }))
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(saved).toEqual(['한', '글'])
  frame.remove()
})
