import { useState } from 'react'

import type { DataTableInput, DataTableOutcome } from './data-table'
import { DialogFrame } from './DialogFrame'
import { useI18n } from './i18n/locale'

export function DataTableDialog({
  initialRange,
  onApply,
  onClose,
}: {
  readonly initialRange: string
  readonly onApply: (input: DataTableInput) => Promise<DataTableOutcome>
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [range, setRange] = useState(initialRange)
  const [rowInput, setRowInput] = useState('')
  const [columnInput, setColumnInput] = useState('')
  const [busy, setBusy] = useState(false)
  const [progress, setProgress] = useState<{
    readonly done: number
    readonly total: number
  } | null>(null)
  const [outcome, setOutcome] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const CELL_REF = /^[A-Za-z]{1,3}\d{1,7}$/
  const RANGE_REF = /^[A-Za-z]{1,3}\d{1,7}(:[A-Za-z]{1,3}\d{1,7})?$/
  const rowFilled = rowInput.trim() !== ''
  const columnFilled = columnInput.trim() !== ''
  const valid =
    RANGE_REF.test(range.trim()) &&
    (!rowFilled || CELL_REF.test(rowInput.trim())) &&
    (!columnFilled || CELL_REF.test(columnInput.trim())) &&
    (rowFilled || columnFilled)

  const apply = async (): Promise<void> => {
    setBusy(true)
    setError(null)
    setOutcome(null)
    setProgress(null)
    try {
      const result = await onApply({
        tableRange: range.trim().toUpperCase(),
        rowInputCell: rowFilled ? rowInput.trim().toUpperCase() : null,
        columnInputCell: columnFilled ? columnInput.trim().toUpperCase() : null,
        onProgress: (done, total) => {
          const percent = Math.floor((done / total) * 100)
          setProgress((previous) =>
            previous && Math.floor((previous.done / previous.total) * 100) === percent
              ? previous
              : { done, total },
          )
        },
      })
      setOutcome(t('dlgDataTableDone', { count: result.cells }))
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure))
    } finally {
      setBusy(false)
    }
  }

  return (
    <DialogFrame
      title={t('appDataTable')}
      actionVariant="primary-action"
      onClose={onClose}
      closeDisabled={busy}
      cancelLabel={t('close')}
      cancelDisabled={busy}
      confirmLabel={busy ? t('dlgDataTableRunningShort') : t('ok')}
      confirmDisabled={!valid || busy}
      onConfirm={() => void apply()}
      error={error}
    >
      <div className="dialog-grid">
        <label>
          {t('dlgDataTableRange')}
          <input
            autoFocus
            value={range}
            placeholder="B4:D8"
            disabled={busy}
            onChange={(event) => setRange(event.target.value)}
          />
        </label>
        <label>
          {t('dlgDataTableRowInput')}
          <input
            value={rowInput}
            placeholder="B1"
            disabled={busy}
            onChange={(event) => setRowInput(event.target.value)}
          />
        </label>
        <label>
          {t('dlgDataTableColumnInput')}
          <input
            value={columnInput}
            placeholder="A4"
            disabled={busy}
            onChange={(event) => setColumnInput(event.target.value)}
          />
        </label>
      </div>
      <p className="dialog-note">{t('dlgDataTableNote')}</p>
      {valid ? null : <p className="dialog-note">{t('dlgDataTableNeedInput')}</p>}
      {busy && progress && (
        <p className="dialog-note">
          {t('dlgDataTableRunning', { done: progress.done, total: progress.total })}
        </p>
      )}
      {outcome && <p className="dialog-note">{outcome}</p>}
    </DialogFrame>
  )
}
