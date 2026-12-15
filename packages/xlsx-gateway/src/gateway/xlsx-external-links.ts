import { callGateway } from './gateway-wasm'
//! Breaking external workbook links (genoffice#2109): turns every formula
//! that references a broken [n] link into the literal its cached value
//! already holds, removes the link's parts and references, and renumbers the
//! [m] indices of the surviving links (the index is the position in
//! <externalReferences>, so removing one shifts every later one).
//!
//! References live in more places than the cell formulas: a defined name, a
//! conditional-formatting rule, a data-validation formula and a chart range can
//! all carry a [n]Sheet!ref too. Those are renumbered with the surviving links;
//! a reference to a link being broken cannot become a literal in place, so the
//! whole break is refused explicitly rather than silently leaving a dangling
//! [n] behind.

import type { EntrySource, MutationPlan } from './xlsx-gateway'
export function transformSheetForLinkBreak(xml: string, broken: readonly number[]): string {
  return callGateway('linkSheet', [xml, broken])
}

/// Rewrites the workbook part: a defined-name body can reference links too, so
/// the surviving ones renumber there. A name that references a link being
/// broken has no literal form, so the break is refused.
export function transformWorkbookForLinkBreak(
  workbookXml: string,
  broken: readonly number[],
): string {
  return callGateway('linkBook', [workbookXml, broken])
}

/// Rewrites a chart part: a chart's <c:f> range can reference a link, so the
/// surviving ones renumber. A range that references a broken link breaks the
/// chart, so the break is refused instead of writing a dangling reference.
export function transformChartForLinkBreak(chartXml: string, broken: readonly number[]): string {
  return callGateway('linkChart', [chartXml, broken])
}

/// Plans the break of the given 1-based link indices: broken formulas become
/// literals, the links' parts and references disappear, surviving [m] indices
/// renumber. The source is read; the returned plan is what an assembler
/// writes. Every refusal happens here, before anything is written.
export async function planExternalLinkBreak(
  source: EntrySource,
  breakIndices: readonly number[],
): Promise<MutationPlan> {
  const broken = [...new Set(breakIndices)].sort((a, b) => a - b)
  if (broken.length === 0 || broken.some((n) => !Number.isInteger(n) || n < 1)) {
    throw new Error('external link indices must be positive integers')
  }
  const workbookXml = await source.readText('xl/workbook.xml')
  const relsXml = await source.readText('xl/_rels/workbook.xml.rels')
  const types = (await source.has('[Content_Types].xml'))
    ? await source.readText('[Content_Types].xml')
    : null
  const plan = callGateway<{
    workbook: string
    rels: string
    types: string | null
    removed: string[]
  }>('partLinks', [workbookXml, relsXml, types, broken])
  const replaced = new Map([
    ['xl/workbook.xml', plan.workbook],
    ['xl/_rels/workbook.xml.rels', plan.rels],
  ])
  if (plan.types !== null) replaced.set('[Content_Types].xml', plan.types)
  const touched = [...replaced.keys()]
  const removedEntries = plan.removed

  for (const path of await source.paths()) {
    if (!/^xl\/worksheets\/[^/]+\.xml$/.test(path)) continue
    const xml = await source.readText(path)
    const transformed = transformSheetForLinkBreak(xml, broken)
    if (transformed !== xml) {
      replaced.set(path, transformed)
      touched.push(path)
    }
  }
  // chart ranges reference cells (and thus links) outside the sheet part
  for (const path of await source.paths()) {
    if (!/^xl\/charts\/[^/]+\.xml$/.test(path)) continue
    const xml = await source.readText(path)
    const transformed = transformChartForLinkBreak(xml, broken)
    if (transformed !== xml) {
      replaced.set(path, transformed)
      touched.push(path)
    }
  }
  return {
    replaced,
    added: new Map(),
    addedBinary: new Map(),
    removedEntries,
    addedEntries: [],
    touchedEntries: touched,
  }
}
