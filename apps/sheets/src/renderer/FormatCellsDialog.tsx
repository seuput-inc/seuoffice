import { useEffect, useRef, useState } from 'react'

import { Dropdown, fontFamilyLabel } from '@seuoffice/ui'

import { ColorDropdown } from './ColorDropdown'
import { draftFromSelection, formatCellsCommands, type FormatCellsDraft } from './format-cells'
import { useI18n, type StringKey } from './i18n/locale'
import {
  clampDecimals,
  CURRENCY_SYMBOLS,
  datePatterns,
  FRACTION_PATTERNS,
  NEGATIVE_STYLES,
  NUMFMT_CATEGORIES,
  numfmtOptionsOf,
  numfmtPattern,
  numfmtPreview,
  sampleValue,
  TIME_PATTERNS,
  todaySerial,
  type NumfmtCategory,
  type NumfmtOptions,
} from './numfmt-dialog'

import type { SelectionFormat } from './selection-format'
import { fontFamilyGroups, useSystemFontFamilies } from './system-fonts'
import { DialogFrame } from './DialogFrame'

/// Excel's Format Cells dialog (⌘1), scoped to what the save pipeline can
/// persist today: number format, alignment, font, border, fill, and
/// protection flags. It opens prefilled with the selection's current format
/// and emits the same command strings the ribbon uses — but only for
/// settings the user actually changed.

const TABS = ['Number', 'Alignment', 'Font', 'Border', 'Fill', 'Protection'] as const
type Tab = (typeof TABS)[number]

const TAB_LABELS: Record<Tab, StringKey> = {
  Number: 'appGroupNumber',
  Alignment: 'appGroupAlignment',
  Font: 'dlgFcFont',
  Border: 'dlgFcTabBorder',
  Fill: 'appFillMenu',
  Protection: 'appGroupProtection',
}

const H_ALIGNMENTS: readonly (readonly [string, StringKey])[] = [
  ['left', 'dlgFcAlignLeft'],
  ['center', 'dlgFcAlignCenter'],
  ['right', 'dlgFcAlignRight'],
  ['justify', 'dlgFcAlignJustify'],
  ['distributed', 'dlgFcAlignDistributed'],
]
const V_ALIGNMENTS: readonly (readonly [string, StringKey])[] = [
  ['top', 'dlgFcAlignTop'],
  ['middle', 'dlgFcAlignCenter'],
  ['bottom', 'dlgFcAlignBottom'],
]
const ROTATIONS: readonly (readonly [string, StringKey])[] = [
  ['0', 'appNone'],
  ['45', 'dlgFcRotCcw'],
  ['-45', 'dlgFcRotCw'],
  ['90', 'dlgFcRotUp'],
  ['-90', 'dlgFcRotDown'],
  ['vertical', 'dlgFcRotVertical'],
]

const NUMFMT_CATEGORY_LABELS: Record<NumfmtCategory, StringKey> = {
  general: 'dlgFcNumGeneral',
  number: 'dlgFcNumNumber',
  currency: 'appCurrency',
  accounting: 'appNumFmtAccounting',
  date: 'dlgHfDate',
  time: 'dlgHfTime',
  percentage: 'appLabelPercent',
  fraction: 'appNumFmtFraction',
  scientific: 'dlgFcNumScientific',
  text: 'dlgFnCatText',
  custom: 'dlgZoomCustom',
}

const FRACTION_LABELS: readonly StringKey[] = [
  'dlgFcFracD1',
  'dlgFcFracD2',
  'dlgFcFracD3',
  'dlgFcFracHalf',
  'dlgFcFracQuarter',
  'dlgFcFracEighth',
  'dlgFcFracSixteenth',
  'dlgFcFracTenth',
]

const DECIMAL_CATEGORIES: readonly NumfmtCategory[] = [
  'number',
  'currency',
  'accounting',
  'percentage',
  'scientific',
]

const FONT_SIZES = ['9', '10', '11', '12', '14', '16', '18', '22', '26']
/// OOXML ST_BorderStyle names offered by the line-style picker; the
/// journal maps them 1:1 to Univer BorderStyleTypes and back to the file.
const BORDER_LINE_STYLES: readonly (readonly [string, StringKey])[] = [
  ['thin', 'dlgFcStyleThin'],
  ['medium', 'dlgFcStyleMedium'],
  ['thick', 'dlgFcStyleThick'],
  ['double', 'dlgFcStyleDouble'],
  ['hair', 'dlgFcStyleHair'],
  ['dashed', 'dlgFcStyleDashed'],
  ['dotted', 'dlgFcStyleDotted'],
]

const BORDER_PRESETS: readonly (readonly [string, StringKey])[] = [
  ['none', 'appNone'],
  ['all', 'dlgFcBorderAll'],
  ['outer', 'dlgFcBorderOutline'],
  ['thick-outer', 'dlgFcBorderThickOutline'],
  ['top', 'dlgFcBorderTop'],
  ['bottom', 'dlgFcBorderBottom'],
  ['left', 'dlgFcBorderLeft'],
  ['right', 'dlgFcBorderRight'],
]

export function FormatCellsDialog({
  selectionFormat,
  anchorValue,
  onCommand,
  onClose,
}: {
  readonly selectionFormat: SelectionFormat | null
  /// Value of the selection's top-left cell, for the number-format preview.
  readonly anchorValue: number | string | null
  readonly onCommand: (command: string) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t, lang } = useI18n()
  const [tab, setTab] = useState<Tab>('Number')
  // The selection format at open time is the change baseline; the live echo
  // must not move it while the dialog is up.
  const initialRef = useRef(draftFromSelection(selectionFormat))
  const initial = initialRef.current
  const [draft, setDraft] = useState(initial)
  const set = <K extends keyof FormatCellsDraft>(key: K, value: FormatCellsDraft[K]): void =>
    setDraft((previous) => ({ ...previous, [key]: value }))

  const [numOptions, setNumOptions] = useState<NumfmtOptions>(() =>
    numfmtOptionsOf(initial.pattern),
  )
  const updateNumfmt = (patch: Partial<NumfmtOptions>): void => {
    const next = { ...numOptions, ...patch }
    setNumOptions(next)
    set('pattern', numfmtPattern(next))
  }
  // Freeze the preview inputs at open time so the sample doesn't tick.
  const previewBase = useRef({ anchor: anchorValue, serial: todaySerial() })
  const sample = sampleValue(
    numOptions.category,
    previewBase.current.anchor,
    previewBase.current.serial,
  )
  const negativeSample = -Math.abs(typeof sample === 'number' ? sample : 1234.56)

  const {
    families: systemFontFamilies,
    info: fontInfo,
    load: loadSystemFonts,
  } = useSystemFontFamilies()
  // the dialog opens from a click, so activation is still live here
  useEffect(() => loadSystemFonts(), [loadSystemFonts])
  // Korean UI: installed Korean fonts first, each with its Korean name (as in the ribbon)
  const koFontInfo = lang === 'ko' ? fontInfo : undefined
  const fontGroups = fontFamilyGroups(systemFontFamilies, draft.family, koFontInfo)
  const sizeOptions =
    !draft.size || FONT_SIZES.includes(draft.size)
      ? FONT_SIZES
      : [...FONT_SIZES, draft.size].sort((a, b) => Number(a) - Number(b))

  function handleApply(): void {
    for (const command of formatCellsCommands(initial, draft)) onCommand(command)
    onClose()
  }

  const unchanged = { value: '', label: t('dlgFcUnchanged') }
  const triStateOptions = [
    unchanged,
    { value: 'on', label: t('dlgFcOn') },
    { value: 'off', label: t('dlgFcOff') },
  ]
  const pickField = (
    labelKey: StringKey,
    value: string,
    options: readonly { value: string; label: string }[],
    onPick: (v: string) => void,
  ): React.JSX.Element => (
    <label key={labelKey}>
      {t(labelKey)}
      <Dropdown ariaLabel={t(labelKey)} value={value} options={options} onPick={onPick} />
    </label>
  )
  const pairOptions = (
    pairs: readonly (readonly [string, StringKey])[],
    withUnchanged = true,
  ): { value: string; label: string }[] => [
    ...(withUnchanged ? [unchanged] : []),
    ...pairs.map(([value, key]) => ({ value, label: t(key) })),
  ]
  const triField = <
    K extends 'wrapText' | 'bold' | 'italic' | 'underline' | 'strike' | 'locked' | 'hidden',
  >(
    labelKey: StringKey,
    key: K,
  ): React.JSX.Element =>
    pickField(labelKey, draft[key], triStateOptions, (v) => set(key, v as FormatCellsDraft[K]))

  return (
    <DialogFrame
      title={t('dlgFcTitle')}
      rawBody
      onClose={onClose}
      onConfirm={handleApply}
      actionVariant="primary-action"
    >
      <nav className="dialog-tabs">
        {TABS.map((candidate) => (
          <button
            key={candidate}
            className={candidate === tab ? 'active' : ''}
            onClick={() => setTab(candidate)}
          >
            {t(TAB_LABELS[candidate])}
          </button>
        ))}
      </nav>
      <section className="dialog-body">
        {tab === 'Number' && (
          <div className="numfmt-tab">
            <div className="numfmt-cats" role="listbox" aria-label={t('dlgFcCategory')}>
              {NUMFMT_CATEGORIES.map((category) => (
                <button
                  key={category}
                  role="option"
                  aria-selected={category === numOptions.category}
                  className={category === numOptions.category ? 'active' : ''}
                  onClick={() =>
                    updateNumfmt(
                      category === 'custom' ? { category, custom: draft.pattern } : { category },
                    )
                  }
                >
                  {t(NUMFMT_CATEGORY_LABELS[category])}
                </button>
              ))}
            </div>
            <div className="numfmt-body">
              <div className="numfmt-field numfmt-sample">
                {t('dlgFcSample')}
                <output>{numfmtPreview(draft.pattern, sample)}</output>
              </div>
              {DECIMAL_CATEGORIES.includes(numOptions.category) && (
                <div className="numfmt-row">
                  <label className="numfmt-field">
                    {t('dlgFcDecimals')}
                    <input
                      type="number"
                      min={0}
                      max={30}
                      value={numOptions.decimals}
                      onChange={(e) =>
                        updateNumfmt({ decimals: clampDecimals(Number(e.target.value)) })
                      }
                    />
                  </label>
                  {(numOptions.category === 'currency' || numOptions.category === 'accounting') && (
                    <label className="numfmt-field">
                      {t('dlgFcCurrencySymbol')}
                      <Dropdown
                        ariaLabel={t('dlgFcCurrencySymbol')}
                        value={numOptions.symbol}
                        options={[
                          { value: '', label: t('appNone') },
                          ...CURRENCY_SYMBOLS.map((symbol) => ({ value: symbol, label: symbol })),
                        ]}
                        onPick={(v) => updateNumfmt({ symbol: v })}
                      />
                    </label>
                  )}
                </div>
              )}
              {numOptions.category === 'number' && (
                <label className="dialog-check">
                  <input
                    type="checkbox"
                    checked={numOptions.thousands}
                    onChange={(e) => updateNumfmt({ thousands: e.target.checked })}
                  />
                  {t('dlgFcThousandsSep')}
                </label>
              )}
              {(numOptions.category === 'number' || numOptions.category === 'currency') && (
                <div className="numfmt-field">
                  {t('dlgFcNegNumbers')}
                  <div className="numfmt-list" role="listbox" aria-label={t('dlgFcNegNumbers')}>
                    {NEGATIVE_STYLES.map((style) => (
                      <button
                        key={style}
                        role="option"
                        aria-selected={style === numOptions.negative}
                        className={`${style === numOptions.negative ? 'active' : ''} ${
                          style.includes('red') ? 'red' : ''
                        }`.trim()}
                        onClick={() => updateNumfmt({ negative: style })}
                      >
                        {numfmtPreview(
                          numfmtPattern({ ...numOptions, negative: style }),
                          negativeSample,
                        )}
                      </button>
                    ))}
                  </div>
                </div>
              )}
              {(numOptions.category === 'date' || numOptions.category === 'time') && (
                <div className="numfmt-field">
                  {t('dlgFcTypeLabel')}
                  <div className="numfmt-list" role="listbox" aria-label={t('dlgFcTypeLabel')}>
                    {(numOptions.category === 'date' ? datePatterns() : TIME_PATTERNS).map(
                      (candidate) => {
                        const key = numOptions.category === 'date' ? 'datePattern' : 'timePattern'
                        return (
                          <button
                            key={candidate}
                            role="option"
                            aria-selected={candidate === numOptions[key]}
                            className={candidate === numOptions[key] ? 'active' : ''}
                            onClick={() => updateNumfmt({ [key]: candidate })}
                          >
                            {numfmtPreview(candidate, sample)}
                          </button>
                        )
                      },
                    )}
                  </div>
                </div>
              )}
              {numOptions.category === 'fraction' && (
                <div className="numfmt-field">
                  {t('dlgFcTypeLabel')}
                  <div className="numfmt-list" role="listbox" aria-label={t('dlgFcTypeLabel')}>
                    {FRACTION_PATTERNS.map((candidate, index) => (
                      <button
                        key={candidate}
                        role="option"
                        aria-selected={candidate === numOptions.fractionPattern}
                        className={candidate === numOptions.fractionPattern ? 'active' : ''}
                        onClick={() => updateNumfmt({ fractionPattern: candidate })}
                      >
                        {t(FRACTION_LABELS[index] ?? 'dlgFcFracD1')}
                      </button>
                    ))}
                  </div>
                </div>
              )}
              {(numOptions.category === 'general' || numOptions.category === 'text') && (
                <p className="numfmt-note">
                  {t(numOptions.category === 'general' ? 'dlgFcGeneralNote' : 'dlgFcTextNote')}
                </p>
              )}
              {numOptions.category === 'custom' && (
                <label className="numfmt-field">
                  {t('dlgFcCustomCode')}
                  <input
                    value={draft.pattern}
                    placeholder="#,##0.00"
                    onChange={(e) => {
                      setNumOptions({ ...numOptions, custom: e.target.value })
                      set('pattern', e.target.value)
                    }}
                  />
                </label>
              )}
            </div>
          </div>
        )}
        {tab === 'Alignment' && (
          <div className="dialog-grid">
            {pickField('dlgFcHorizontal', draft.hAlign, pairOptions(H_ALIGNMENTS), (v) =>
              set('hAlign', v),
            )}
            {pickField('dlgFcVertical', draft.vAlign, pairOptions(V_ALIGNMENTS), (v) =>
              set('vAlign', v),
            )}
            {triField('dlgFcWrapText', 'wrapText')}
            {pickField('dlgFcOrientation', draft.rotation, pairOptions(ROTATIONS), (v) =>
              set('rotation', v),
            )}
            <label>
              {t('dlgFcIndent')}
              <input
                type="number"
                min="0"
                max="250"
                value={draft.indent}
                placeholder={t('dlgFcUnchanged')}
                onChange={(e) => set('indent', e.target.value)}
              />
            </label>
          </div>
        )}
        {tab === 'Font' && (
          <div className="dialog-grid">
            {pickField(
              'dlgFcFont',
              draft.family,
              [
                unchanged,
                ...[
                  ...fontGroups.common,
                  ...[...fontGroups.hangul, ...fontGroups.system].filter(
                    (f) => !fontGroups.common.includes(f),
                  ),
                ].map((f) => ({ value: f, label: fontFamilyLabel(f, koFontInfo) })),
              ],
              (v) => set('family', v),
            )}
            {pickField(
              'dlgFcSize',
              draft.size,
              [unchanged, ...sizeOptions.map((s) => ({ value: s, label: s }))],
              (v) => set('size', v),
            )}
            {triField('appBold', 'bold')}
            {triField('appItalic', 'italic')}
            {triField('appUnderline', 'underline')}
            {triField('appStrikethrough', 'strike')}
            <label>
              {t('dlgFcColor')}
              <ColorDropdown
                label={t('dlgFcColor')}
                value={draft.fontColor || '#000000'}
                onPick={(hex) => {
                  if (hex) set('fontColor', hex)
                }}
              />
            </label>
          </div>
        )}
        {tab === 'Border' && (
          <div className="dialog-grid">
            {pickField('dlgFcBorderPresets', draft.border, pairOptions(BORDER_PRESETS), (v) =>
              set('border', v),
            )}
            {pickField(
              'dlgFcBorderStyle',
              draft.borderStyle,
              pairOptions(BORDER_LINE_STYLES, false),
              (v) => set('borderStyle', v),
            )}
            <label>
              {t('dlgFcColor')}
              <ColorDropdown
                label={t('dlgFcColor')}
                value={draft.borderColor}
                onPick={(hex) => {
                  if (hex) set('borderColor', hex)
                }}
              />
            </label>
          </div>
        )}
        {tab === 'Fill' && (
          <div className="dialog-grid">
            <label>
              {t('dlgFcBackground')}
              <ColorDropdown
                label={t('dlgFcBackground')}
                value={draft.fill || '#ffffff'}
                disabled={draft.noFill}
                onPick={(hex) => {
                  if (hex) set('fill', hex)
                }}
              />
            </label>
            <label className="dialog-check">
              <input
                type="checkbox"
                checked={draft.noFill}
                onChange={(e) => set('noFill', e.target.checked)}
              />
              {t('dlgFcNoFill')}
            </label>
          </div>
        )}
        {tab === 'Protection' && (
          <div className="dialog-grid">
            {triField('dlgFcLocked', 'locked')}
            {triField('dlgFcHidden', 'hidden')}
            <p className="dialog-note">{t('dlgFcProtectionNote')}</p>
          </div>
        )}
      </section>
    </DialogFrame>
  )
}
