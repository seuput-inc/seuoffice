import {
  commonAiStrings,
  commonErrorStrings,
  commonUiStrings,
  defineStrings,
  mergeAppStrings,
} from '@seuoffice/i18n'
import { en } from './app/en'
import { ko } from './app/ko'

/** User-visible strings of the HWP editor host (layered on top of @seuoffice/i18n common dicts). */
export const strings = mergeAppStrings(
  commonUiStrings,
  commonAiStrings,
  commonErrorStrings,
  defineStrings({ en, ko }),
)
