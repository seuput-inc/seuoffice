import { useState } from 'react'

import {
  DEFAULT_SHEET_PROTECTION_ALLOW,
  SHEET_PROTECTION_PERMISSIONS,
  type SheetProtectionAllow,
  type SheetProtectionPermission,
} from '@seuoffice/xlsx-gateway/gateway/xlsx-protection'

import { DialogFrame } from './DialogFrame'
import { useI18n, type StringKey } from './i18n/locale'

const PERMISSION_LABELS: Record<SheetProtectionPermission, StringKey> = {
  selectLockedCells: 'dlgProtAllowSelectLockedCells',
  selectUnlockedCells: 'dlgProtAllowSelectUnlockedCells',
  formatCells: 'dlgProtAllowFormatCells',
  formatColumns: 'dlgProtAllowFormatColumns',
  formatRows: 'dlgProtAllowFormatRows',
  insertColumns: 'dlgProtAllowInsertColumns',
  insertRows: 'dlgProtAllowInsertRows',
  insertHyperlinks: 'dlgProtAllowInsertHyperlinks',
  deleteColumns: 'dlgProtAllowDeleteColumns',
  deleteRows: 'dlgProtAllowDeleteRows',
  sort: 'appSort',
  autoFilter: 'dlgProtAllowAutoFilter',
  pivotTables: 'dlgProtAllowPivotTables',
  objects: 'dlgProtAllowObjects',
  scenarios: 'dlgProtAllowScenarios',
}

export function ProtectSheetDialog({
  mode,
  onProtect,
  onUnprotect,
  onClose,
}: {
  readonly mode: 'protect' | 'unprotect'
  readonly onProtect: (request: {
    password: string | null
    allow: SheetProtectionAllow
  }) => Promise<string | null>
  readonly onUnprotect: (password: string) => Promise<string | null>
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [allow, setAllow] = useState<SheetProtectionAllow>(DEFAULT_SHEET_PROTECTION_ALLOW)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const title = t(mode === 'protect' ? 'appProtectSheet' : 'appUnprotectSheet')

  const apply = (): void => {
    if (busy) return
    if (mode === 'protect' && password !== confirm) {
      setError(t('appPasswordsMismatch'))
      return
    }
    setBusy(true)
    const run =
      mode === 'protect'
        ? onProtect({ password: password === '' ? null : password, allow })
        : onUnprotect(password)
    void run
      .then((failed) => {
        if (failed !== null) setError(failed)
        else onClose()
      })
      .catch((reason: unknown) => {
        setError(reason instanceof Error ? reason.message : String(reason))
      })
      .finally(() => setBusy(false))
  }

  const onEnter = (event: React.KeyboardEvent): void => {
    if (event.key === 'Enter') apply()
  }

  return (
    <DialogFrame
      title={title}
      actionVariant="primary-action"
      onClose={onClose}
      onConfirm={apply}
      confirmDisabled={busy}
      error={error}
    >
      <div className="dialog-grid">
        <label>
          {t(mode === 'protect' ? 'dlgProtectSheetPassword' : 'dlgUnprotectSheetPrompt')}
          <input
            autoFocus
            type="password"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
            onKeyDown={onEnter}
          />
        </label>
        {mode === 'protect' && (
          <label>
            {t('dlgProtectSheetConfirm')}
            <input
              type="password"
              value={confirm}
              onChange={(event) => setConfirm(event.target.value)}
              onKeyDown={onEnter}
            />
          </label>
        )}
      </div>
      {mode === 'protect' && (
        <>
          <p className="dialog-note">{t('dlgProtectSheetAllow')}</p>
          <ul className="protect-sheet-allow">
            {SHEET_PROTECTION_PERMISSIONS.map((permission) => (
              <li key={permission}>
                <label>
                  <input
                    type="checkbox"
                    checked={allow[permission]}
                    onChange={(event) => setAllow({ ...allow, [permission]: event.target.checked })}
                  />
                  {t(PERMISSION_LABELS[permission])}
                </label>
              </li>
            ))}
          </ul>
        </>
      )}
    </DialogFrame>
  )
}
