import { commonStrings, mergeAppStrings } from '@seuoffice/i18n'
import { aiStrings } from './strings-ai'
import { appStrings } from './strings-app'

export const strings = mergeAppStrings(commonStrings, appStrings, aiStrings)
