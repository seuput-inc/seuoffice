import { commonStrings, mergeAppStrings } from '@seuoffice/i18n'
import { aiStrings } from './strings-ai'
import { appStrings } from './strings-app'
import { editStrings } from './strings-edit'
import { translateStrings } from './strings-translate'

/**
 * Every dictionary of the editor, merged per language on top of `@seuoffice/i18n`
 * common strings: reading (`app/`), editing (`edit/`), the AI panel (`ai/`) and
 * book translation (`translate/`).
 */
export const strings = mergeAppStrings(
  commonStrings,
  appStrings,
  editStrings,
  aiStrings,
  translateStrings,
)
