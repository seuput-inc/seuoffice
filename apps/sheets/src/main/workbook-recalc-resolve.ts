import { z } from 'zod'
import {
  workbookRecalcResultSchema,
  type WorkbookRecalcRequest,
  type WorkbookRecalcResult,
} from '../shared/desktop-api'

/** What the engine's `recalc_cells` answers: cells addressed by file sheet name */
export const sidecarRecalcResultSchema = z
  .object({
    cells: z.array(
      z
        .object({
          sheet: z.string(),
          row: z.number().int().nonnegative(),
          column: z.number().int().nonnegative(),
          formatted: z.string(),
          number: z.number().optional(),
          // a formula that evaluates to TRUE/FALSE; formatted spells it
          boolean: z.boolean().optional(),
          isError: z.boolean().optional(),
          isFormula: z.boolean(),
        })
        .strict(),
    ),
    cached: z.boolean().optional(),
  })
  .strict()

/** A recalc request's edits and reads, addressed by file sheet name as the engine reads them */
export interface ResolvedRecalcRequest {
  edits: { sheet: string; row: number; column: number; input: string }[]
  reads: { sheet: string; range: WorkbookRecalcRequest['reads'][number]['range'] }[]
}

/**
 * Resolve a recalc request's sheet ids (Univer ids) to the file's sheet names.
 * A sheet added this session has no file part, so it fails closed before the
 * engine sees it. Pure, so the desktop handler and the web build share it.
 */
export function resolveRecalcRequest(
  sheetNames: ReadonlyMap<string, string>,
  request: WorkbookRecalcRequest,
): ResolvedRecalcRequest {
  const fileSheetName = (sheetId: string): string => {
    const name = sheetNames.get(sheetId)
    if (name === undefined) throw new Error(`Unknown sheet for recalculation: ${sheetId}`)
    return name
  }
  return {
    edits: request.edits.map((edit) => ({
      sheet: fileSheetName(edit.sheetId),
      row: edit.row,
      column: edit.column,
      input: edit.input,
    })),
    reads: request.reads.map((read) => ({ sheet: fileSheetName(read.sheetId), range: read.range })),
  }
}

/** The engine's answer back in Univer sheet ids; cells of sheets the session does not know are dropped */
export function recalcResultForRenderer(
  sheetNames: ReadonlyMap<string, string>,
  answer: unknown,
): WorkbookRecalcResult {
  const result = sidecarRecalcResultSchema.parse(answer)
  const idsByName = new Map([...sheetNames].map(([id, name]) => [name, id]))
  return workbookRecalcResultSchema.parse({
    cells: result.cells.flatMap((cell) => {
      const sheetId = idsByName.get(cell.sheet)
      if (sheetId === undefined) return []
      return [
        {
          sheetId,
          row: cell.row,
          column: cell.column,
          formatted: cell.formatted,
          ...(cell.number === undefined ? {} : { number: cell.number }),
          ...(cell.boolean === undefined ? {} : { boolean: cell.boolean }),
          ...(cell.isError ? { isError: true } : {}),
          isFormula: cell.isFormula,
        },
      ]
    }),
  })
}
