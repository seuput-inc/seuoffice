import {
  commonAiStrings,
  commonErrorStrings,
  commonUiStrings,
  mergeAppStrings,
} from '@seuoffice/i18n'
import { aiStrings } from './strings-ai'
import { appStrings } from './strings-app'
import { dialogStrings } from './strings-dialogs'

export const strings = mergeAppStrings(
  commonUiStrings,
  commonAiStrings,
  commonErrorStrings,
  appStrings,
  dialogStrings,
  aiStrings,
)
