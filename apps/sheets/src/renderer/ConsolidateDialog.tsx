import { useState } from 'react'

import { Dropdown } from '@seuoffice/ui'

import {
  isValidConsolidateReference,
  type ConsolidateConfig,
  type ConsolidateFn,
} from './consolidate'
import { DialogFrame } from './DialogFrame'
import { useI18n } from './i18n/locale'

export function ConsolidateDialog({
  defaultReference,
  targetLabel,
  onCreate,
  onClose,
}: {
  readonly defaultReference: string
  readonly targetLabel: string
  readonly onCreate: (config: ConsolidateConfig) => string | null
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [fn, setFn] = useState<ConsolidateFn>('sum')
  const [references, setReferences] = useState<string[]>([])
  const [input, setInput] = useState(defaultReference)
  const [leftLabels, setLeftLabels] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const addReference = (): string | null => {
    const trimmed = input.trim()
    if (trimmed === '') return null
    if (!isValidConsolidateReference(trimmed)) return t('dlgConsBadRef', { ref: trimmed })
    if (references.includes(trimmed)) {
      setInput('')
      return null
    }
    setReferences([...references, trimmed])
    setInput('')
    return null
  }

  return (
    <DialogFrame
      title={t('appConsolidate')}
      rawBody
      actionVariant="primary-action"
      onClose={onClose}
      error={error}
      onConfirm={() => {
        const pending = input.trim()
        let all = references
        if (pending !== '') {
          if (!isValidConsolidateReference(pending)) {
            setError(t('dlgConsBadRef', { ref: pending }))
            return
          }
          if (!references.includes(pending)) all = [...references, pending]
        }
        if (all.length === 0) {
          setError(t('dlgConsNeedOneRef'))
          return
        }
        const failure = onCreate({ fn, references: all, leftLabels })
        setError(failure)
        if (failure === null) onClose()
      }}
    >
      <div className="dialog-grid">
        <label>
          {t('dlgConsFunction')}
          <Dropdown
            ariaLabel={t('dlgConsFunction')}
            value={fn}
            options={[
              { value: 'sum', label: t('appFnSum') },
              { value: 'count', label: t('appStatCount') },
              { value: 'average', label: t('appFnAverage') },
              ...(leftLabels
                ? []
                : [
                    { value: 'max', label: t('appFnMax') },
                    { value: 'min', label: t('appFnMin') },
                  ]),
            ]}
            onPick={(v) => setFn(v as ConsolidateFn)}
          />
        </label>
        <label className="dialog-span">
          {t('dlgGoToRef')}
          <span className="input-row">
            <input
              value={input}
              placeholder="Sheet2!A1:C5"
              onChange={(event) => setInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter') {
                  event.preventDefault()
                  setError(addReference())
                }
              }}
            />
            <button className="secondary" onClick={() => setError(addReference())}>
              {t('dlgNmAdd')}
            </button>
          </span>
        </label>
        {references.length > 0 && (
          <ul className="reference-list" aria-label={t('dlgConsAllRefs')}>
            {references.map((reference) => (
              <li key={reference}>
                <code>{reference}</code>
                <button
                  className="secondary"
                  aria-label={t('dlgConsDeleteRef', { ref: reference })}
                  onClick={() => setReferences(references.filter((entry) => entry !== reference))}
                >
                  {t('delete')}
                </button>
              </li>
            ))}
          </ul>
        )}
        <label className="dialog-check dialog-span">
          <input
            type="checkbox"
            checked={leftLabels}
            onChange={(event) => {
              setLeftLabels(event.target.checked)
              if (event.target.checked && (fn === 'max' || fn === 'min')) setFn('sum')
            }}
          />
          {t('dlgConsLeftLabels')}
        </label>
        <p className="dialog-note dialog-span">
          {leftLabels
            ? t('dlgConsNoteLabels', { target: targetLabel })
            : t('dlgConsNotePosition', { target: targetLabel })}
        </p>
      </div>
    </DialogFrame>
  )
}
