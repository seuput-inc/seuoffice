/**
 * The error codes a cell may cache as `t="e"`: the ECMA-376 Part 1 set (18.17.2) and the ones
 * Excel writes since dynamic arrays and data types (#SPILL!, #CALC!, #FIELD! and the rest), the
 * same list the formula reader recognizes as error literals. Excel reports a file whose cached
 * error is any other text as corrupt.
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
  '#SPILL!',
  '#CALC!',
  '#FIELD!',
  '#BLOCKED!',
  '#CONNECT!',
  '#BUSY!',
  '#UNKNOWN!',
  '#PYTHON!',
  '#EXTERNAL!',
])

/// True for an error a file may cache; false for one only a formula engine has (IronCalc's
/// #CIRC!, #ERROR!, #N/IMPL!)
export function isOoxmlCellError(text: string): boolean {
  return OOXML_CELL_ERRORS.has(text)
}
