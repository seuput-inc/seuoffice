/// Formula model for pivot calculated fields: a small expression language of
/// basic arithmetic + parentheses + field references, evaluated safely (no
/// eval). Field references may be wrapped in single quotes or written as bare
/// names; aligned with the syntax subset of Excel calculated fields'
/// cacheField@formula for easy OOXML round-trips. Parsing and evaluation run
/// in the Rust pivot engine (crates/xlsx-pivot, formula.rs).
import { callPivotEngine, PivotFormulaError } from './pivot-wasm'

export { PivotFormulaError }

/// A parsed formula. Opaque: its canonical text, and what evaluation needs.
export interface PivotFormulaAst {
  /// the formula as given, which parses back to the same tree over `names`
  readonly formula: string
  readonly names: readonly string[]
  /// normalized output (formatPivotFormula)
  readonly text: string
  /// field references in evaluation order
  readonly fields: readonly string[]
}

/// Parses a formula: an optional leading `=`; field references normalized to
/// the names given (case- and surrounding-space-insensitive). Throws
/// PivotFormulaError on a syntax error or an unknown field.
export function parsePivotFormula(formula: string, fieldNames: readonly string[]): PivotFormulaAst {
  const parsed = callPivotEngine('parsePivotFormula', [formula, fieldNames]) as {
    text: string
    fields: string[]
  }
  return { formula, names: fieldNames, text: parsed.text, fields: parsed.fields }
}

/// Evaluation: field references resolve through valueOf (under calculated-field
/// semantics, the group's aggregated field value; empty groups count as 0);
/// division by 0 returns null (the caller blanks the cell).
export function evaluatePivotFormula(
  ast: PivotFormulaAst,
  valueOf: (fieldName: string) => number | null,
): number | null {
  const values = ast.fields.map((name) => valueOf(name) ?? null)
  return callPivotEngine('evaluatePivotFormula', [ast.formula, ast.names, values]) as number | null
}

/// Normalized output: field references are always single-quoted (inner quotes
/// escaped as ''), compatible with Excel's cacheField@formula notation; all
/// operations are explicitly parenthesized to avoid precedence ambiguity.
export function formatPivotFormula(ast: PivotFormulaAst): string {
  return ast.text
}
