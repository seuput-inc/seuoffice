import { useState } from 'react'

import { DialogFrame } from './DialogFrame'
import { useI18n, type StringKey } from './i18n/locale'
import {
  PASTE_SPECIAL_OPERATIONS,
  PASTE_SPECIAL_TYPES,
  pasteSpecialAvailability,
  type PasteSpecialOperation,
  type PasteSpecialOptions,
  type PasteSpecialSource,
  type PasteSpecialType,
} from './paste-special'

const TYPE_LABELS: Readonly<Record<PasteSpecialType, StringKey>> = {
  all: 'dlgFnCatAll',
  formulas: 'appTabFormulas',
  values: 'dlgFrLookInValue',
  formats: 'dlgPasteSpecialFormats',
  comments: 'dlgPasteSpecialComments',
  validation: 'dlgPasteSpecialValidation',
  'all-source-theme': 'dlgPasteSpecialAllSourceTheme',
  'all-except-borders': 'dlgPasteSpecialAllExceptBorders',
  'col-widths': 'dlgPasteSpecialColWidths',
  'formulas-numfmt': 'dlgPasteSpecialFormulasNumfmt',
  'values-numfmt': 'dlgPasteSpecialValuesNumfmt',
  'all-merge-cf': 'dlgPasteSpecialAllMergeCf',
}

const OPERATION_LABELS: Readonly<Record<PasteSpecialOperation, StringKey>> = {
  none: 'appNone',
  add: 'dlgPasteSpecialOpAdd',
  subtract: 'dlgPasteSpecialOpSubtract',
  multiply: 'dlgPasteSpecialOpMultiply',
  divide: 'dlgPasteSpecialOpDivide',
}

export function PasteSpecialDialog({
  source,
  onApply,
  onClose,
}: {
  readonly source: PasteSpecialSource
  readonly onApply: (options: PasteSpecialOptions) => Promise<string | null>
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const availability = pasteSpecialAvailability(source)
  const [type, setType] = useState<PasteSpecialType>('all')
  const [operation, setOperation] = useState<PasteSpecialOperation>('none')
  const [skipBlanks, setSkipBlanks] = useState(false)
  const [transpose, setTranspose] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const canPaste = availability.types.has(type) && !busy
  const run = (link: boolean): void => {
    setBusy(true)
    void onApply({ type, operation, skipBlanks, transpose, link }).then((failure) => {
      setBusy(false)
      setError(failure)
      if (failure === null) onClose()
    })
  }

  const radio = (
    name: string,
    value: string,
    checked: boolean,
    enabled: boolean,
    label: string,
    onPick: () => void,
  ): React.JSX.Element => (
    <label key={value} className={`dialog-check${enabled ? '' : ' is-disabled'}`}>
      <input type="radio" name={name} checked={checked} disabled={!enabled} onChange={onPick} />
      {label}
    </label>
  )

  return (
    <DialogFrame
      title={t('appPasteSpecial')}
      className="format-cells-dialog paste-special-dialog"
      bodyClassName="dialog-body paste-special-body"
      actionVariant="primary-action"
      onClose={onClose}
      onConfirm={() => run(false)}
      confirmDisabled={!canPaste}
      confirmOnEnter
      error={error}
      extraActions={
        <button
          className="secondary"
          disabled={!availability.link || busy}
          onClick={() => run(true)}
        >
          {t('dlgPasteSpecialLink')}
        </button>
      }
    >
      <fieldset className="paste-special-group paste-special-types">
        <legend>{t('paste')}</legend>
        {PASTE_SPECIAL_TYPES.map((option) =>
          radio(
            'paste-special-type',
            option,
            type === option,
            availability.types.has(option),
            t(TYPE_LABELS[option]),
            () => setType(option),
          ),
        )}
      </fieldset>
      <fieldset className="paste-special-group paste-special-operations">
        <legend>{t('dlgPasteSpecialOperation')}</legend>
        {PASTE_SPECIAL_OPERATIONS.map((option) =>
          radio(
            'paste-special-operation',
            option,
            operation === option,
            availability.operation || option === 'none',
            t(OPERATION_LABELS[option]),
            () => setOperation(option),
          ),
        )}
      </fieldset>
      <div className="paste-special-flags">
        <label className={`dialog-check${availability.skipBlanks ? '' : ' is-disabled'}`}>
          <input
            type="checkbox"
            checked={skipBlanks}
            disabled={!availability.skipBlanks}
            onChange={(event) => setSkipBlanks(event.target.checked)}
          />
          {t('dlgPasteSpecialSkipBlanks')}
        </label>
        <label className={`dialog-check${availability.transpose ? '' : ' is-disabled'}`}>
          <input
            type="checkbox"
            checked={transpose}
            disabled={!availability.transpose}
            onChange={(event) => setTranspose(event.target.checked)}
          />
          {t('dlgPasteSpecialTranspose')}
        </label>
      </div>
      {source.kind === 'none' && <p className="dialog-note">{t('dlgPasteSpecialNothing')}</p>}
      {source.kind === 'text' && <p className="dialog-note">{t('dlgPasteSpecialExternal')}</p>}
      {source.kind === 'internal' && source.cut && (
        <p className="dialog-note">{t('dlgPasteSpecialCut')}</p>
      )}
    </DialogFrame>
  )
}
