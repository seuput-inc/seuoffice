import { useState } from 'react'

import { DialogFrame } from './DialogFrame'
import { useI18n } from './i18n/locale'

import type { GoToNameEntry } from './goto'

export function GoToDialog({
  names,
  onGo,
  onClose,
}: {
  readonly names: readonly GoToNameEntry[]
  readonly onGo: (ref: string) => string | null
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [reference, setReference] = useState('')
  const [error, setError] = useState<string | null>(null)

  const go = (ref: string): void => {
    const failure = onGo(ref)
    setError(failure)
    if (failure === null) onClose()
  }

  return (
    <DialogFrame
      title={t('dlgGoToTitle')}
      actionVariant="primary-action"
      onClose={onClose}
      onConfirm={() => go(reference)}
      confirmLabel={t('dlgGoToGo')}
      confirmDisabled={reference.trim() === ''}
      error={error}
    >
      <div className="dialog-grid">
        <label className="dialog-span">
          {t('dlgGoToRef')}
          <input
            autoFocus
            value={reference}
            placeholder={t('dlgGoToRefPlaceholder')}
            onChange={(event) => setReference(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && reference.trim() !== '') go(reference)
            }}
          />
        </label>
      </div>
      {names.length > 0 && (
        <ul className="goto-name-list">
          {names.map((entry) => (
            <li key={entry.name}>
              <button
                type="button"
                data-tip={t('dlgGoToNameHint', { ref: entry.ref })}
                onClick={() => setReference(entry.name)}
                onDoubleClick={() => go(entry.name)}
              >
                <strong>{entry.name}</strong>
                <span>{entry.ref}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <p className="dialog-note">{t('dlgGoToNote')}</p>
    </DialogFrame>
  )
}
