// @vitest-environment jsdom
import { CellValueType } from '@univerjs/core'
import { AUTO_FILL_APPLY_TYPE } from '@univerjs/sheets'
import { IRenderManagerService } from '@univerjs/engine-render'
import {
  AutoFillUIController,
  IEditorBridgeService,
  SheetsRenderService,
} from '@univerjs/sheets-ui'
import { Subject } from 'rxjs'
import { bootWorkbook } from './univer-workbook'
import { describe, expect, it } from 'vitest'

import { installCtrlDragFill, invertedFillType } from '../src/renderer/ctrl-drag-fill'

const one = { rows: [0], cols: [0] }

describe('invertedFillType', () => {
  it('turns a lone number into a series, which the default drag would only copy', () => {
    expect(invertedFillType(one, () => ({ v: 1008 }))).toBe(AUTO_FILL_APPLY_TYPE.SERIES)
    expect(invertedFillType(one, () => ({ v: '7', t: CellValueType.NUMBER }))).toBe(
      AUTO_FILL_APPLY_TYPE.SERIES,
    )
  })

  it('copies everything the default drag would extend', () => {
    expect(invertedFillType({ rows: [0, 1], cols: [0] }, () => ({ v: 1 }))).toBe(
      AUTO_FILL_APPLY_TYPE.COPY,
    )
    expect(invertedFillType(one, () => ({ v: 'Item 1' }))).toBe(AUTO_FILL_APPLY_TYPE.COPY)
    expect(invertedFillType(one, () => null)).toBe(AUTO_FILL_APPLY_TYPE.COPY)
    expect(invertedFillType(one, () => ({ v: 3, f: '=A1+2' }))).toBe(AUTO_FILL_APPLY_TYPE.COPY)
    expect(invertedFillType(one, () => ({ v: 3, si: 'shared-1' }))).toBe(AUTO_FILL_APPLY_TYPE.COPY)
  })
})

it('fills on the first drag before the deferred UI controllers start and undoes it', async () => {
  const runtime = bootWorkbook()
  // The app installs its hooks before the canvas has registered its services.
  const hook = installCtrlDragFill(runtime)
  const canvas = document.body.appendChild(document.createElement('canvas'))
  // The headless workbook supplies the commands. Stand in for the canvas
  // services with just a selection and the handle's release event.
  const injector = runtime.univer.__getInjector() as unknown as { add(provider: unknown[]): void }
  const selectionFilled$ = new Subject()
  const control = {
    model: { startColumn: 0, endColumn: 0, startRow: 0, endRow: 0 },
    selectionFilled$,
    fillControl: {
      onDblclick$: { subscribeEvent: () => ({ dispose() {} }) },
      onPointerDown$: { subscribeEvent: () => ({ dispose() {} }) },
    },
  }
  const renderer = { with: () => ({ getSelectionControls: () => [control] }) }
  injector.add([IRenderManagerService, { useValue: { getRenderUnitById: () => renderer } }])
  injector.add([IEditorBridgeService, { useValue: { isVisible: () => ({ visible: false }) } }])
  injector.add([
    SheetsRenderService,
    { useValue: { registerSkeletonChangingMutations: () => ({ dispose() {} }) } },
  ])
  injector.add([AutoFillUIController])
  try {
    const range = runtime.univerAPI.getActiveWorkbook()!.getActiveSheet().getRange('A1:A3')
    canvas.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
    canvas.dispatchEvent(new MouseEvent('pointerup', { bubbles: true }))
    selectionFilled$.next({ ...control.model, endRow: 2 })
    await expect.poll(() => range.getValues()).toEqual([[10], [10], [10]])
    await runtime.univerAPI.undo()
    expect(range.getValues()).toEqual([[10], [20], [null]])
  } finally {
    canvas.remove()
    hook.dispose()
    runtime.univer.dispose()
  }
})
