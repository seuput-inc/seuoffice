import { useState } from 'react'

import { WORKBOOK_PASSWORD_MAX_LENGTH } from '../shared/desktop-api'
import { DialogFrame } from './DialogFrame'
import { useI18n } from './i18n/locale'

export function ChangeWorkbookPasswordDialog({
  onSubmit,
  onClose,
}: {
  readonly onSubmit: (password: string) => Promise<string | null>
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [password, setPassword] = useState('')
  const [confirmation, setConfirmation] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const submit = async (): Promise<void> => {
    if (busy || !password || !confirmation) return
    if (password !== confirmation) {
      setError(t('appPasswordsMismatch'))
      return
    }
    // Said here rather than cut short by the field: a password trimmed
    // without a word is one its owner does not know.
    if (password.length > WORKBOOK_PASSWORD_MAX_LENGTH) {
      setError(t('appPasswordTooLong', { max: WORKBOOK_PASSWORD_MAX_LENGTH }))
      return
    }
    setBusy(true)
    setError(null)
    try {
      const failure = await onSubmit(password)
      if (failure) setError(failure)
      else onClose()
    } catch (reason: unknown) {
      setError(reason instanceof Error ? reason.message : t('appPasswordUpdateFailed'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <DialogFrame
      className="format-cells-dialog encrypted-workbook-password-dialog change-workbook-password-dialog"
      title={t('appChangePasswordTitle')}
      onClose={onClose}
      closeOnBackdrop={!busy}
      cancelDisabled={busy}
      actionVariant="primary-action"
      onConfirm={() => void submit()}
      confirmLabel={busy ? t('appPasswordUpdating') : t('appUpdatePassword')}
      confirmDisabled={busy || !password || !confirmation}
      confirmOnEnter
      error={error}
    >
      <p className="encrypted-workbook-password-copy">{t('appChangePasswordCopy')}</p>
      {(
        [
          ['appNewPasswordLabel', password, setPassword, true],
          ['appConfirmPasswordLabel', confirmation, setConfirmation, false],
        ] as const
      ).map(([labelKey, value, setValue, autoFocus]) => (
        <label key={labelKey}>
          {t(labelKey)}
          <input
            autoFocus={autoFocus}
            autoComplete="new-password"
            maxLength={1024}
            type="password"
            value={value}
            disabled={busy}
            onChange={(event) => setValue(event.target.value)}
          />
        </label>
      ))}
    </DialogFrame>
  )
}
