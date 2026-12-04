/**
 * The error codes a cell may cache as `t="e"` (ECMA-376 Part 1, 18.17.2). Excel stores the
 * newer ones (#SPILL!, #CALC!) as #VALUE! with rich value metadata, and reports a file whose
 * cached error is any other text as corrupt.
 */
const OOXML_CELL_ERRORS: ReadonlySet<string> = new Set([
  '#NULL!',
  '#DIV/0!',
  '#VALUE!',
  '#REF!',
  '#NAME?',
  '#NUM!',
  '#N/A',
  '#GETTING_DATA',
])

/// True for an error a file may cache; false for one only a formula engine has (IronCalc's
/// #CIRC!, #ERROR!, #N/IMPL!)
export function isOoxmlCellError(text: string): boolean {
  return OOXML_CELL_ERRORS.has(text)
}
