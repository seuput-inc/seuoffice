import { commonAiStrings } from './common-ai'
import { commonErrorStrings } from './common-errors'
import { commonUiStrings } from './common-ui'
import { mergeAppStrings } from './merge'

/**
 * Combined renderer dictionary merging common UI, AI, and error keys across all
 * supported UI languages. Apps can layer their own shards on top via
 * `mergeAppStrings(commonStrings, appStrings, ...)`, or pick individual shards.
 */
export const commonStrings = mergeAppStrings(commonUiStrings, commonAiStrings, commonErrorStrings)

export type CommonStringKey = keyof typeof commonStrings.en
