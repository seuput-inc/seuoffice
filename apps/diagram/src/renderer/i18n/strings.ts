import { commonStrings, mergeAppStrings } from '@seuoffice/i18n'
import { aiStrings } from './strings-ai'
import { appStrings } from './strings-app'

/**
 * Every dictionary of the editor, merged per language on top of `@seuoffice/i18n`
 * common strings.
 */
export const strings = mergeAppStrings(commonStrings, appStrings, aiStrings)
