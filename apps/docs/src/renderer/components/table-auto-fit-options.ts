import type { TableAutoFitMode } from '@seuoffice/docx-engine'
import type { StringKey } from '../i18n/locale'

export const TABLE_AUTO_FIT_OPTIONS: Array<[TableAutoFitMode, StringKey]> = [
  ['contents', 'ribbonAutoFitContents'],
  ['window', 'ribbonAutoFitWindow'],
  ['fixed', 'ribbonFixedColumnWidth'],
]

export type TablePropertiesTab = 'table' | 'row' | 'column' | 'cell' | 'alt'
