// @vitest-environment jsdom
/**
 * A workbook opened for viewing (renderer/web-view-input.ts): Univer reads keys from a hidden
 * editable block per editor and focuses it on opening and on a press in the grid. A phone shows
 * its keyboard for a focused block that takes text, so in view mode each block takes none, while
 * it stays focusable for a hardware keyboard's moves and copies.
 */
import { beforeAll, describe, expect, it } from 'vitest'
import { blockEditingInput } from '../src/renderer/web-view-input'

/** A hidden editor block as Univer's DocSelectionRenderService builds one */
function univerEditor(): HTMLDivElement {
  const container = document.createElement('div')
  const parent = document.createElement('div')
  const input = document.createElement('div')
  input.contentEditable = 'true'
  input.dataset['uComp'] = 'editor'
  parent.append(input)
  container.append(parent)
  document.body.append(container)
  return input
}

const settled = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0))

describe('view mode', () => {
  let early: HTMLDivElement
  beforeAll(() => {
    early = univerEditor()
    blockEditingInput()
  })

  it('leaves no Univer editor that takes text, made before or after it started', async () => {
    const late = univerEditor()
    await settled()
    for (const editor of [early, late]) {
      expect(editor.getAttribute('contenteditable')).toBe('false')
      expect(editor.getAttribute('inputmode')).toBe('none')
    }
  })

  it('keeps the editor focusable, so a keyboard copy still reaches Univer', async () => {
    const editor = univerEditor()
    await settled()
    editor.focus()
    expect(document.activeElement).toBe(editor)
    expect(editor.tabIndex).toBe(-1)
  })

  it("leaves the page's own fields alone: the find box is typed in", async () => {
    const find = document.createElement('input')
    document.body.append(find)
    await settled()
    expect(find.readOnly).toBe(false)
    expect(find.hasAttribute('inputmode')).toBe(false)
  })
})
