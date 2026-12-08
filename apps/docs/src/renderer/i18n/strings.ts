import { commonStrings, mergeAppStrings } from '@seuoffice/i18n'
import { aiStrings } from './strings-ai'
import { appStrings } from './strings-app'
import { editorStrings } from './strings-editor'
import { ribbonStrings } from './strings-ribbon'
import { tableStrings } from './strings-table'
import { zoteroStrings } from './strings-zotero'

export const strings = mergeAppStrings(
  commonStrings,
  appStrings,
  ribbonStrings,
  tableStrings,
  editorStrings,
  aiStrings,
  zoteroStrings,
)
