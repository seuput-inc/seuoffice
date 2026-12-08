import { useState } from 'react'

import { DialogFrame } from './DialogFrame'
import {
  type FillSeriesDateUnit,
  type FillSeriesDirection,
  type FillSeriesOptions,
  type FillSeriesType,
  parseSeriesNumber,
} from './fill-series'
import type { FillSeriesContext } from './fill-series-apply'
import { type StringKey, useI18n } from './i18n/locale'

const DIRECTIONS: readonly [FillSeriesDirection, string][] = [
  ['rows', 'dlgFsRows'],
  ['columns', 'dlgFsColumns'],
]
const TYPES: readonly [FillSeriesType, string][] = [
  ['linear', 'dlgFsLinear'],
  ['growth', 'dlgFsGrowth'],
  ['date', 'dlgHfDate'],
  ['autofill', 'dlgFsAutoFill'],
]
const DATE_UNITS: readonly [FillSeriesDateUnit, string][] = [
  ['day', 'dlgFsDay'],
  ['weekday', 'dlgFsWeekday'],
  ['month', 'dlgFsMonth'],
  ['year', 'dlgFsYear'],
]

export function FillSeriesDialog({
  context,
  defaultType,
  onApply,
  onClose,
}: {
  readonly context: FillSeriesContext
  readonly defaultType: FillSeriesType
  readonly onApply: (options: FillSeriesOptions) => string | null
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [direction, setDirection] = useState<FillSeriesDirection>(context.direction)
  const [type, setType] = useState<FillSeriesType>(defaultType)
  const [dateUnit, setDateUnit] = useState<FillSeriesDateUnit>('day')
  const [trend, setTrend] = useState(false)
  const [step, setStep] = useState('1')
  const [stop, setStop] = useState('')
  const [error, setError] = useState<string | null>(null)

  const stepValue = parseSeriesNumber(step, false)
  const stopValue = parseSeriesNumber(stop, type === 'date', context.date1904)
  const trendable = type === 'linear' || type === 'growth'
  const valid =
    (trend && trendable) || (stepValue !== null && (stop.trim() === '' || stopValue !== null))

  const apply = (): void => {
    const failure = onApply({
      direction,
      type,
      dateUnit,
      trend: trend && trendable,
      step: stepValue ?? 1,
      stop: trend && trendable ? null : stopValue,
      date1904: context.date1904,
    })
    if (failure) setError(failure)
    else onClose()
  }

  const radioGroup = <T extends string>(
    name: string,
    label: string,
    choices: readonly [T, string][],
    value: T,
    onChange: (next: T) => void,
    disabled = false,
  ): React.JSX.Element => (
    <fieldset className="dialog-fieldset" disabled={disabled}>
      <legend>{label}</legend>
      {choices.map(([choice, key]) => (
        <label key={choice} className="dialog-check">
          <input
            type="radio"
            name={name}
            checked={value === choice}
            onChange={() => onChange(choice)}
          />
          {t(key as StringKey)}
        </label>
      ))}
    </fieldset>
  )

  return (
    <DialogFrame
      title={t('dlgFillSeriesTitle')}
      className="format-cells-dialog fill-series-dialog"
      actionVariant="primary-action"
      onClose={onClose}
      onConfirm={apply}
      confirmDisabled={!valid}
      error={error}
    >
      <div className="fill-series-groups">
        {radioGroup('fs-direction', t('dlgFsSeriesIn'), DIRECTIONS, direction, setDirection)}
        {radioGroup('fs-type', t('dlgFsType'), TYPES, type, setType)}
        {radioGroup(
          'fs-unit',
          t('dlgFsDateUnit'),
          DATE_UNITS,
          dateUnit,
          setDateUnit,
          type !== 'date',
        )}
      </div>
      <div className="dialog-grid">
        <label className="dialog-check dialog-span">
          <input
            type="checkbox"
            checked={trend && trendable}
            disabled={!trendable}
            onChange={(event) => setTrend(event.target.checked)}
          />
          {t('dlgFsTrend')}
        </label>
        <label>
          {t('dlgFsStepValue')}
          <input
            autoFocus
            value={step}
            disabled={trend && trendable}
            onChange={(event) => setStep(event.target.value)}
          />
        </label>
        <label>
          {t('dlgFsStopValue')}
          <input
            value={stop}
            disabled={trend && trendable}
            onChange={(event) => setStop(event.target.value)}
          />
        </label>
      </div>
    </DialogFrame>
  )
}
