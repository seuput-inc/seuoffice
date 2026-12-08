import { useState } from 'react'

import { DialogFrame } from './DialogFrame'
import { useI18n } from './i18n/locale'
import { clampZoomPercent, SHEET_ZOOM_MAX, SHEET_ZOOM_MIN } from './zoom-range'

const PRESETS = [200, 100, 75, 50, 25] as const
type Choice = (typeof PRESETS)[number] | 'fit' | 'custom'

export function ZoomDialog({
  zoomPercent,
  onCommand,
  onClose,
}: {
  readonly zoomPercent: number
  readonly onCommand: (command: string) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const preset = PRESETS.find((value) => value === zoomPercent)
  const [choice, setChoice] = useState<Choice>(preset ?? 'custom')
  const [custom, setCustom] = useState(String(zoomPercent))
  const [error, setError] = useState(false)

  const apply = (): void => {
    if (choice === 'fit') {
      onCommand('zoom-to-selection')
    } else if (choice === 'custom') {
      const value = Number(custom.trim().replace(/%$/, ''))
      if (!Number.isFinite(value) || value !== clampZoomPercent(value)) {
        setError(true)
        return
      }
      onCommand(`zoom:${value}`)
    } else {
      onCommand(`zoom:${choice}`)
    }
    onClose()
  }

  return (
    <DialogFrame
      title={t('appZoomLabel')}
      className="format-cells-dialog zoom-dialog"
      actionVariant="primary-action"
      onClose={onClose}
      onConfirm={apply}
      confirmOnEnter
      error={error ? t('dlgZoomRangeError', { min: SHEET_ZOOM_MIN, max: SHEET_ZOOM_MAX }) : null}
    >
      <fieldset className="zoom-choices">
        <legend>{t('dlgZoomMagnification')}</legend>
        {PRESETS.map((value) => (
          <label key={value} className="dialog-check">
            <input
              type="radio"
              name="zoom-choice"
              autoFocus={choice === value}
              checked={choice === value}
              onChange={() => setChoice(value)}
            />
            {value}%
          </label>
        ))}
        <label className="dialog-check">
          <input
            type="radio"
            name="zoom-choice"
            checked={choice === 'fit'}
            onChange={() => setChoice('fit')}
          />
          {t('dlgZoomFitSelection')}
        </label>
        <label className="dialog-check zoom-custom">
          <input
            type="radio"
            name="zoom-choice"
            checked={choice === 'custom'}
            onChange={() => setChoice('custom')}
          />
          {t('dlgZoomCustom')}
          <input
            type="number"
            min={SHEET_ZOOM_MIN}
            max={SHEET_ZOOM_MAX}
            autoFocus={choice === 'custom'}
            value={custom}
            onFocus={() => setChoice('custom')}
            onChange={(event) => {
              setCustom(event.target.value)
              setError(false)
            }}
          />
          %
        </label>
      </fieldset>
    </DialogFrame>
  )
}
