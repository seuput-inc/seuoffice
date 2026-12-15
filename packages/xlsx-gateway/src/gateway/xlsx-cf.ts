import { callGateway } from './gateway-wasm'
/// Declarative conditional-formatting save: the renderer snapshots the full
/// Univer rule set of a dirty sheet and this module rewrites every
/// `<conditionalFormatting>` section from it (mirroring the filter recipe).
/// Highlight styles intern as new dxf entries in the stylesheet.

export class CfEditError extends Error {}

export interface CfCellArea {
  readonly startRow: number
  readonly endRow: number
  readonly startColumn: number
  readonly endColumn: number
}

/// One rule in the Univer conditional-formatting model shape (validated
/// structurally here — unknown shapes fail the save rather than guess).
export interface CfWireRule {
  readonly ranges: readonly CfCellArea[]
  readonly stopIfTrue: boolean
  readonly rule: Record<string, unknown>
}

export interface DxfSink {
  internDxf(dxfXml: string): number
}

/// OOXML-representable icon sets; Univer's extras (3Triangles, 3Stars,
/// 5Boxes, …) are x14-only and fail closed.
export const OOXML_ICON_SETS = new Set([
  '3Arrows',
  '3ArrowsGray',
  '3Flags',
  '3TrafficLights1',
  '3TrafficLights2',
  '3Signs',
  '3Symbols',
  '3Symbols2',
  '4Arrows',
  '4ArrowsGray',
  '4RedToBlack',
  '4Rating',
  '4TrafficLights',
  '5Arrows',
  '5ArrowsGray',
  '5Quarters',
  '5Rating',
])

/// Univer's iconMap lists most sets best-icon-first, but the rating sets run
/// worst-first, so their iconId sequence flips relative to the file order.
export const WORST_FIRST_ICON_SETS = new Set(['4Rating', '5Rating'])

/// Whether a Univer icon-set config round-trips to base OOXML: one
/// whitelisted set with icons in natural or fully reversed order.
export function iconSetSaveable(config: unknown): boolean {
  return callGateway('iconOrder', [config])
}

/// Dry-runs the rule serializer so the UI can reject a rule the save would
/// fail closed on (same code path — zero drift). Returns the save-side error
/// message, or null when the rule is saveable.
export function cfRuleUnsaveableReason(rule: Record<string, unknown>): string | null {
  return callGateway('cfReason', [rule])
}

export function buildDxfXml(style: unknown): string {
  return callGateway('dxf', [style])
}
