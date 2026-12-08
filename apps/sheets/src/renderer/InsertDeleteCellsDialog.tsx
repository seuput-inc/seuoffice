import { useState } from 'react'

import { DialogFrame } from './DialogFrame'
import { useI18n } from './i18n/locale'
import { CELLS_CHOICES, DEFAULT_CELLS_CHOICE } from './insert-delete-cells'
import type { CellsChoice, CellsMode } from './insert-delete-cells'

const LABEL_KEYS = {
  insert: {
    'shift-horizontal': 'dlgCellsShiftRight',
    'shift-vertical': 'dlgCellsShiftDown',
    'entire-row': 'dlgCellsEntireRow',
    'entire-column': 'dlgCellsEntireColumn',
  },
  delete: {
    'shift-horizontal': 'dlgCellsShiftLeft',
    'shift-vertical': 'dlgCellsShiftUp',
    'entire-row': 'dlgCellsEntireRow',
    'entire-column': 'dlgCellsEntireColumn',
  },
} as const

export function InsertDeleteCellsDialog({
  mode,
  onApply,
  onClose,
}: {
  readonly mode: CellsMode
  readonly onApply: (choice: CellsChoice) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [choice, setChoice] = useState<CellsChoice>(DEFAULT_CELLS_CHOICE)
  const title = t(mode === 'insert' ? 'appTabInsert' : 'delete')

  const apply = (): void => {
    onApply(choice)
    onClose()
  }

  return (
    <DialogFrame
      title={title}
      className="format-cells-dialog cells-dialog"
      bodyClassName="dialog-body cells-dialog-body"
      bodyRole="radiogroup"
      actionVariant="primary-action"
      onClose={onClose}
      onConfirm={apply}
      confirmOnEnter
    >
      {CELLS_CHOICES.map((option) => (
        <label key={option} className="dialog-check">
          <input
            type="radio"
            name="insert-delete-cells"
            autoFocus={option === DEFAULT_CELLS_CHOICE}
            checked={choice === option}
            onChange={() => setChoice(option)}
          />
          {t(LABEL_KEYS[mode][option])}
        </label>
      ))}
    </DialogFrame>
  )
}
