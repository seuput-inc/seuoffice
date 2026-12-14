export { LEGACY_DOC_ERROR_CODES, LegacyDocError, isLegacyDocError } from './errors'
export type { LegacyDocErrorCode } from './errors'
export { convertLegacyDocToDocx } from './convert'

/** Preflight limits for the host before copying a document to WASM. */
export const LEGACY_DOC_LIMITS = {
  maxBytes: 256 * 1024 * 1024,
  maxStreamBytes: 128 * 1024 * 1024,
} as const
