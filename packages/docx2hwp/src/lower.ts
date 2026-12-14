import { type ParsedDoc, readSections, readSectionSettings } from '@seuoffice/docx-engine'
import { EngineError } from '@seuoffice/engine-wasm'
import { convertOffice } from '@seuoffice/engine-wasm/converters'
import type { LossFeature, LossLedger } from './losses'
import type { HwpPlan, NumberingPlan } from './model'

import type { EnginePlan } from './write'

export const DEFAULT_FACE = '함초롬바탕'

const MAX_MODEL = 64 * 1024 * 1024
const decoder = new TextDecoder()
const encoder = new TextEncoder()

function revive(_key: string, value: unknown): unknown {
  if (_key !== 'bytes' || typeof value !== 'string') return value
  const binary = atob(value)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
}

export function invokeConverter(json: string): Uint8Array {
  if (json.length > MAX_MODEL) throw new EngineError('limits_exceeded', 'limits_exceeded')
  const input = encoder.encode(json)
  if (input.byteLength > MAX_MODEL) throw new EngineError('limits_exceeded', 'limits_exceeded')
  return convertOffice('docx', input)
}

export function lowerDocument(doc: ParsedDoc, ledger: LossLedger): HwpPlan
export function lowerDocument(doc: ParsedDoc, ledger: LossLedger, write: true): EnginePlan
export function lowerDocument(
  doc: ParsedDoc,
  ledger: LossLedger,
  write = false,
): HwpPlan | EnginePlan {
  const sections = readSections(doc).map((section) => section.settings)
  if (!sections.length) sections.push(readSectionSettings(doc))
  // Leave original ZIP bytes, embedded fonts and editor-only state in the host.
  const json = JSON.stringify({
    sections,
    write,
    blocks: doc.blocks,
    numbering: Object.fromEntries(doc.numbering),
    comments: doc.comments.map(({ id }) => ({ id })),
    inks: doc.inks.map(() => true),
    watermarkText: !!doc.watermarkText,
    watermarkPicture: !!doc.watermarkPicture,
    protection: doc.protection,
    titlePg: doc.titlePg,
    evenAndOddHeaders: doc.evenAndOddHeaders,
    headerParas: doc.headerParas,
    footerParas: doc.footerParas,
    headerFirst: !!doc.headerFirst,
    headerEven: !!doc.headerEven,
    footerFirst: !!doc.footerFirst,
    footerEven: !!doc.footerEven,
    headerImages: doc.headerImages?.map(() => true),
    footerImages: doc.footerImages?.map(() => true),
    footnotes: doc.footnotes,
    endnotes: doc.endnotes,
  })
  const { losses, numberings, ...plan } = JSON.parse(
    decoder.decode(invokeConverter(json)),
    revive,
  ) as (Omit<HwpPlan, 'numberings'> | Omit<EnginePlan, 'numberings'>) & {
    losses: [LossFeature, string][]
    numberings: Record<string, NumberingPlan>
  }
  for (const [feature, location] of losses) ledger.note(feature, location)
  return { ...plan, numberings: new Map(Object.entries(numberings)) }
}
