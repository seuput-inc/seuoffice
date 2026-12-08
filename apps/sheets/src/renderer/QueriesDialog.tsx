import { useEffect, useState } from 'react'

import type { WorkbookQueriesResult } from '../shared/desktop-api'
import { DialogFrame } from './DialogFrame'
import { useI18n } from './i18n/locale'

type Query = WorkbookQueriesResult[number]

const KIND_KEY = {
  powerQuery: 'dlgQueriesKindPowerQuery',
  web: 'dlgQueriesKindWeb',
  text: 'dlgQueriesKindText',
  database: 'dlgQueriesKindDatabase',
  other: 'dlgQueriesKindOther',
} as const

function qualifiedRange(destination: NonNullable<Query['destination']>): string {
  return `'${destination.sheet.replaceAll("'", "''")}'!${destination.range}`
}

export function QueriesDialog({
  load,
  onGo,
  onClose,
}: {
  readonly load: () => Promise<WorkbookQueriesResult>
  readonly onGo: (ref: string) => string | null
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [queries, setQueries] = useState<WorkbookQueriesResult | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let alive = true
    load().then(
      (result) => alive && setQueries(result),
      (err: unknown) => alive && setError(err instanceof Error ? err.message : String(err)),
    )
    return () => {
      alive = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const go = (destination: NonNullable<Query['destination']>): void => {
    const failure = onGo(qualifiedRange(destination))
    if (failure === null) onClose()
    else setError(failure)
  }

  return (
    <DialogFrame
      title={t('dlgQueriesTitle')}
      onClose={onClose}
      error={error ? t('dlgQueriesError', { error }) : null}
      footer={
        <div className="dialog-actions">
          <button className="primary-action" autoFocus onClick={onClose}>
            {t('close')}
          </button>
        </div>
      }
    >
      {queries?.length === 0 && <p className="dialog-note">{t('dlgQueriesEmpty')}</p>}
      {queries && queries.length > 0 && (
        <ul className="goto-name-list">
          {queries.map((query, index) => {
            const destination = query.destination
            const detail = [
              t(KIND_KEY[query.kind]),
              destination
                ? t('dlgQueriesLoaded', {
                    rows: destination.rows,
                    target: `${destination.table ?? destination.sheet} (${qualifiedRange(destination)})`,
                  })
                : t('dlgQueriesConnectionOnly'),
              query.source,
            ]
              .filter(Boolean)
              .join(' · ')
            return (
              <li key={`${index}:${query.name}`}>
                <button
                  type="button"
                  disabled={!destination}
                  data-tip={destination ? t('dlgQueriesGoHint') : query.description}
                  onClick={() => destination && go(destination)}
                >
                  <strong>{query.name}</strong>
                  <span>{detail}</span>
                </button>
              </li>
            )
          })}
        </ul>
      )}
      {queries && queries.length > 0 && <p className="dialog-note">{t('dlgQueriesNote')}</p>}
    </DialogFrame>
  )
}
