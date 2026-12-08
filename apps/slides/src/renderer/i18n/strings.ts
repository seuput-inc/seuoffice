import { commonStrings, mergeAppStrings } from '@seuoffice/i18n'
import { aiStrings } from './strings-ai'
import { appStrings } from './strings-app'
import { paneStrings } from './strings-panes'
import { ribbonStrings } from './strings-ribbon'

export const strings = mergeAppStrings(
  commonStrings,
  appStrings,
  ribbonStrings,
  paneStrings,
  aiStrings,
)
