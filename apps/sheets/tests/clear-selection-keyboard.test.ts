import { describe, expect, it } from 'vitest'

import {
  isClearSelectionHotkey,
  isFormulaBarKeyTarget,
  isGridKeyTarget,
  shouldInterceptClearSelection,
  captureHistoryShortcut,
  SKIP_HOST_SELECTOR,
  type ClearSelectionKeyEvent,
} from '../src/renderer/clear-selection-keyboard'

function keyEvent(
  key: string,
  hosts: readonly string[],
  extra: Partial<ClearSelectionKeyEvent> = {},
): ClearSelectionKeyEvent {
  return {
    key,
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    defaultPrevented: false,
    isComposing: false,
    target: {
      closest(selector: string) {
        return hosts.some((host) => selector === host || selector.includes(host)) ? {} : null
      },
    },
    ...extra,
  }
}

describe('isClearSelectionHotkey', () => {
  it('matches unmodified Delete and Backspace', () => {
    expect(
      isClearSelectionHotkey({
        key: 'Delete',
        metaKey: false,
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
      }),
    ).toBe(true)
    expect(
      isClearSelectionHotkey({
        key: 'Backspace',
        metaKey: false,
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
      }),
    ).toBe(true)
  })

  it('ignores modifiers and other keys', () => {
    expect(
      isClearSelectionHotkey({
        key: 'Backspace',
        metaKey: false,
        ctrlKey: false,
        altKey: false,
        shiftKey: true,
      }),
    ).toBe(false)
    expect(
      isClearSelectionHotkey({
        key: 'Delete',
        metaKey: false,
        ctrlKey: true,
        altKey: false,
        shiftKey: false,
      }),
    ).toBe(false)
    expect(
      isClearSelectionHotkey({
        key: 'Enter',
        metaKey: false,
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
      }),
    ).toBe(false)
  })
})

describe('shouldInterceptClearSelection', () => {
  it('does not erase the selection on an IME Backspace before compositionstart', () => {
    const event = { ...keyEvent('Backspace', []), keyCode: 229 }
    expect(shouldInterceptClearSelection(event, false)).toBe(false)
  })

  it('intercepts grid-hosted contenteditable (Univer hidden editor)', () => {
    const hosts = ['[contenteditable="true"]', '#univer-container']
    expect(shouldInterceptClearSelection(keyEvent('Backspace', hosts), false)).toBe(true)
    expect(shouldInterceptClearSelection(keyEvent('Delete', hosts), false)).toBe(true)
  })

  it('does not intercept while a cell is being edited', () => {
    expect(shouldInterceptClearSelection(keyEvent('Backspace', []), true)).toBe(false)
  })

  it('does not intercept native inputs, including Univer panel fields', () => {
    expect(
      shouldInterceptClearSelection(keyEvent('Backspace', ['input, textarea, select']), false),
    ).toBe(false)
    expect(
      shouldInterceptClearSelection(
        keyEvent('Backspace', ['[data-u-comp="input"]', '#univer-container']),
        false,
      ),
    ).toBe(false)
    expect(
      shouldInterceptClearSelection(
        keyEvent('Backspace', ['[data-u-comp="panel"]', '#univer-container']),
        false,
      ),
    ).toBe(false)
  })

  it('does not intercept app chrome contenteditable outside the grid', () => {
    expect(
      shouldInterceptClearSelection(keyEvent('Backspace', ['[contenteditable="true"]']), false),
    ).toBe(false)
  })

  it('does not intercept the formula bar or a focused visual', () => {
    expect(
      shouldInterceptClearSelection(
        keyEvent('Backspace', ['[data-u-comp="formula-bar"]', '#univer-container']),
        false,
      ),
    ).toBe(false)
    expect(shouldInterceptClearSelection(keyEvent('Delete', ['.shape-editable']), false)).toBe(
      false,
    )
  })

  it('does not intercept dialog fields', () => {
    expect(shouldInterceptClearSelection(keyEvent('Backspace', ['[role="dialog"]']), false)).toBe(
      false,
    )
  })

  it('lists Univer chrome hosts in the skip selector', () => {
    expect(SKIP_HOST_SELECTOR).toContain('[data-u-comp="input"]')
    expect(SKIP_HOST_SELECTOR).toContain('[data-u-comp="panel"]')
    expect(SKIP_HOST_SELECTOR).toContain('[data-u-comp="formula-bar"]')
  })

  it('gates the cell-mutating shortcuts the same way (isGridKeyTarget)', () => {
    // Shared with ⌘5 / Alt+= / Ctrl+; and PageUp/PageDown in ExcelShell: the
    // grid's hidden focus host is the only editable that counts as the grid.
    const grid = keyEvent('5', ['[contenteditable="true"]', '#univer-container']).target
    expect(isGridKeyTarget(grid)).toBe(true)
    expect(isGridKeyTarget(null)).toBe(true)
    // Univer's own find/replace and rule-panel inputs sit INSIDE the Univer
    // container yet must never be mistaken for the grid.
    expect(
      isGridKeyTarget(keyEvent('5', ['input, textarea, select', '#univer-container']).target),
    ).toBe(false)
    expect(
      isGridKeyTarget(keyEvent('5', ['[data-u-comp="input"]', '#univer-container']).target),
    ).toBe(false)
    expect(
      isGridKeyTarget(keyEvent('5', ['[data-u-comp="formula-bar"]', '#univer-container']).target),
    ).toBe(false)
    // App fields: AI composer (contenteditable outside the grid), dialogs.
    expect(isGridKeyTarget(keyEvent('5', ['[contenteditable="true"]']).target)).toBe(false)
    expect(isGridKeyTarget(keyEvent('5', ['[role="dialog"]']).target)).toBe(false)
  })

  it('does not intercept the sheet-tab rename editor (r161)', () => {
    // a contenteditable INSIDE the sheet container — the in-container rule
    // alone would intercept it, so the tab item must be in the skip list
    expect(
      shouldInterceptClearSelection(
        keyEvent('Backspace', ['[data-u-comp="slide-tab-item"]', '#univer-container']),
        false,
      ),
    ).toBe(false)
    expect(
      shouldInterceptClearSelection(
        keyEvent('Delete', ['[data-u-comp="slide-tab-item"]', '#univer-container']),
        false,
      ),
    ).toBe(false)
  })
})

describe('isFormulaBarKeyTarget', () => {
  it('is true only inside the formula bar', () => {
    expect(isFormulaBarKeyTarget(keyEvent('u', ['formula-bar']).target)).toBe(true)
    expect(isFormulaBarKeyTarget(keyEvent('u', ['input']).target)).toBe(false)
    expect(isFormulaBarKeyTarget(null)).toBe(false)
  })
})

describe('captureHistoryShortcut', () => {
  const yEvent = (extra: Partial<ClearSelectionKeyEvent> = {}, hosts: readonly string[] = []) => ({
    ...keyEvent('y', hosts, { ctrlKey: true, ...extra }),
    code: 'KeyY',
  })

  it('claims Ctrl/Cmd+Y on the grid', () => {
    expect(captureHistoryShortcut(yEvent(), false, false)).toBe('redo-or-repeat')
    expect(captureHistoryShortcut(yEvent({ ctrlKey: false, metaKey: true }), false, false)).toBe(
      'redo-or-repeat',
    )
  })

  it('allows redo from a focused tab but leaves its name editor alone', () => {
    const tab = '[data-u-comp="slide-tab-item"]'
    expect(captureHistoryShortcut(yEvent({}, [tab]), false, false)).toBe('redo-or-repeat')
    expect(
      captureHistoryShortcut(yEvent({}, [tab, '[contenteditable="true"]']), false, false),
    ).toBeNull()
  })

  it('routes Cmd+Z and Cmd+Shift+Z from a tab only outside rename mode', () => {
    const event = {
      ...yEvent({ metaKey: true, ctrlKey: false }, ['[data-u-comp="slide-tab-item"]']),
      key: 'ㅋ',
      code: 'KeyZ',
    }
    expect(captureHistoryShortcut(event, false, false)).toBe('undo')
    expect(captureHistoryShortcut({ ...event, shiftKey: true }, false, false)).toBe('redo')
    expect(
      captureHistoryShortcut(
        {
          ...event,
          target: keyEvent('ㅋ', ['[data-u-comp="slide-tab-item"]', '[contenteditable="true"]'])
            .target,
        },
        false,
        false,
      ),
    ).toBeNull()
  })

  it('leaves other chords, editing, modals and text fields alone', () => {
    expect(captureHistoryShortcut({ ...yEvent(), code: 'KeyZ' }, false, false)).toBeNull()
    expect(captureHistoryShortcut(yEvent({ shiftKey: true }), false, false)).toBeNull()
    expect(captureHistoryShortcut(yEvent({ altKey: true }), false, false)).toBeNull()
    expect(captureHistoryShortcut(yEvent({ ctrlKey: false }), false, false)).toBeNull()
    expect(captureHistoryShortcut(yEvent({ defaultPrevented: true }), false, false)).toBeNull()
    expect(captureHistoryShortcut(yEvent({ isComposing: true }), false, false)).toBeNull()
    expect(captureHistoryShortcut(yEvent(), true, false)).toBeNull()
    expect(captureHistoryShortcut(yEvent(), false, true)).toBeNull()
    expect(captureHistoryShortcut(yEvent({}, ['input, textarea, select']), false, false)).toBeNull()
  })
})
