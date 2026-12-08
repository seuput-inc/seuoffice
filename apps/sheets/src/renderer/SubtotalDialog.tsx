import { useState } from 'react'
import { Dropdown } from '@seuoffice/ui'
import { DialogFrame } from './DialogFrame'
import type { PivotField } from './PivotDialog'
import { useI18n } from './i18n/locale'

export interface SubtotalConfig {
  readonly groupCol: number
  readonly valueCol: number
  readonly agg: 'sum' | 'count' | 'average'
}

export function SubtotalDialog({
  fields,
  onCreate,
  onClose,
}: {
  readonly fields: readonly PivotField[]
  readonly onCreate: (config: SubtotalConfig) => string | null
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [groupCol, setGroupCol] = useState(fields[0]?.colIndex ?? 0)
  const [valueCol, setValueCol] = useState(fields[1]?.colIndex ?? fields[0]?.colIndex ?? 0)
  const [agg, setAgg] = useState<SubtotalConfig['agg']>('sum')
  const [error, setError] = useState<string | null>(null)
  const fieldOpts = fields.map((field) => ({ value: String(field.colIndex), label: field.label }))

  return (
    <DialogFrame
      title={t('appSubtotal')}
      rawBody
      actionVariant="primary-action"
      onClose={onClose}
      cancelLabel={t('cancel')}
      onConfirm={
        fields.length > 0
          ? () => {
              const failure = onCreate({ groupCol, valueCol, agg })
              setError(failure)
              if (failure === null) onClose()
            }
          : undefined
      }
      error={error}
    >
      {fields.length === 0 ? (
        <p className="dialog-note">{t('dlgSubtotalNoFields')}</p>
      ) : (
        <div className="dialog-grid">
          <label>
            {t('dlgSubtotalGroupBy')}
            <Dropdown
              ariaLabel={t('dlgSubtotalGroupBy')}
              value={String(groupCol)}
              options={fieldOpts}
              onPick={(v) => setGroupCol(Number(v))}
            />
          </label>
          <label>
            {t('dlgSubtotalFunction')}
            <Dropdown
              ariaLabel={t('dlgSubtotalFunction')}
              value={agg}
              options={[
                { value: 'sum', label: t('appFnSum') },
                { value: 'count', label: t('appStatCount') },
                { value: 'average', label: t('appFnAverage') },
              ]}
              onPick={(v) => setAgg(v as SubtotalConfig['agg'])}
            />
          </label>
          <label>
            {t('dlgSubtotalAddTo')}
            <Dropdown
              ariaLabel={t('dlgSubtotalAddTo')}
              value={String(valueCol)}
              options={fieldOpts}
              onPick={(v) => setValueCol(Number(v))}
            />
          </label>
          <p className="dialog-note">{t('dlgSubtotalNote')}</p>
        </div>
      )}
    </DialogFrame>
  )
}
