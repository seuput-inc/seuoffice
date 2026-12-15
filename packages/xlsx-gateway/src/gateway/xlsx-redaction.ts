import { callGateway } from './gateway-wasm'
import { parseSheetElements } from './xlsx-sheets'
import { type StructuralOp } from './xlsx-structure'

/// Withholding cell values from the model: the marks live in a custom package
/// part, `xl/gxRedactions.json`.
///
/// Why a part of our own, rather than a feature Excel already has:
///
/// - **`<protectedRanges>`** means "the user may not edit this", which is the
///   opposite promise, and it is inert without `<sheetProtection>` — a carrier
///   that only works when a feature it does not want is switched off.
/// - **Cell notes** would rewrite the whole comment set and the VML drawing,
///   destroying the reader's own notes.
/// - **`<definedNames>`** is the closest fit — a name plus a range — but Excel's
///   name grammar is `^[\p{L}_\\][\p{L}\p{N}_.\\]*$` (no spaces, no hyphens) and a
///   name may not repeat within a sheet. A label like "Client Phone" cannot be
///   written, and the label is the one string the model is allowed to see, so
///   mangling it is not an option.
///
/// The defined-name *name* really is that narrow, but the formula behind it is
/// free text, so `applyRedactionNameMirror` below writes the label there. That
/// mirror is not the record — the part is, and stays authoritative whenever it
/// is readable — it is what survives a reader that rebuilds the package and
/// drops what it does not model. See its own comment for what it does and does
/// not promise.
///
/// A part of our own is inert (Excel ignores a relationship type it does not
/// know), keeps the label byte-exact, has no uniqueness constraint, and — the
/// decisive point — is never parsed by the cell pipeline. The worksheet writer
/// fully regenerates an edited cell and drops attributes it does not model
/// (see `patchCellStyleOnly`), so any per-cell carrier would be fragile; this
/// one lives beside the cells and no cell operation can touch it.
///
/// The save side is preservation by construction: `save_archive` copies every
/// entry it was not told to replace byte-for-byte (`archive.rs:209`), and
/// `readArchiveEntryText` reads any entry back, so no engine API was needed.

export class RedactionError extends Error {}
/** One withheld rectangle, in zero-based screen coordinates. */
export interface RedactionMark {
  readonly startRow: number
  readonly endRow: number
  readonly startColumn: number
  readonly endColumn: number
  readonly label: string
  /**
   * The fill the cell carried before the mark, so clearing can put it back.
   *
   * A mark is visible — it tints its cells, or nothing on the grid would say
   * which ones are withheld — and a tint written over the reader's own colour
   * would destroy it. Carrying the previous value in the mark makes clearing
   * restore rather than blank, which is the whole reason the mark is allowed
   * to touch formatting at all. `null` means the cell had no fill.
   *
   * Absent (older parts, and marks whose cells were never tinted) reads the
   * same as `null`: there is nothing to put back, so clearing removes the fill.
   */
  // `| undefined` explicitly: the repo compiles with exactOptionalPropertyTypes,
  // and the zod schema on the save path infers exactly that for a
  // `.nullish()` field.
  readonly previousFill?: string | null | undefined
}

/** Every mark on one sheet. Keyed by name, like `SheetProtectedRangesState`. */
export interface SheetRedactionState {
  readonly sheetName: string
  readonly marks: readonly RedactionMark[]
}

export const REDACTION_PART_PATH = 'xl/gxRedactions.json'
const WORKBOOK_RELS_PATH = 'xl/_rels/workbook.xml.rels'
const CONTENT_TYPES_PATH = '[Content_Types].xml'
/// The slice of `PackageEditor` this module needs. Declared structurally (as
/// `xlsx-notes.ts` does for its own) so importing the editor here would not
/// close a cycle with `xlsx-gateway.ts`, which calls into this file.
export interface RedactionPackage {
  has(path: string): Promise<boolean>
  readText(path: string): Promise<string>
  write(path: string, content: string): void
  add(path: string, content: string): void
  remove(path: string): void
}

export function parseRedactionPart(text: string): SheetRedactionState[] {
  return callGateway('readMarks', [text], RedactionError)
}

export function serializeRedactionPart(states: readonly SheetRedactionState[]): string {
  return callGateway('writeMarks', [states], RedactionError)
}

/**
 * Re-key the marks for the sheet edits this save also performs.
 *
 * A sheet renamed in the same save would otherwise orphan its marks: the part
 * is keyed by name, the new name carries no marks, and the reader's withheld
 * values would silently become visible to the model. A removed sheet's marks go
 * with it — the cells they described no longer exist.
 *
 * A sheet added as a copy of another takes that sheet's marks with it. The
 * save seeds the copy's part from the source sheet as the file holds it and
 * replays the row and column ops addressed to the copy on top, so the copy's
 * marks are the source's marks in file coordinates moved through the copy's
 * own ops — not the source's, which describe what happened to the source
 * after the copy was taken. The source is looked up by its name in the file,
 * so a source renamed or removed in the same save still hands its marks over.
 */
export function rekeyRedactionStates(
  states: readonly SheetRedactionState[],
  renames: readonly { readonly sheetName: string; readonly newName: string }[],
  removals: readonly string[],
  structuralOps: readonly {
    readonly sheetName: string
    readonly ops: readonly StructuralOp[]
  }[] = [],
  additions: readonly {
    readonly name: string
    readonly sourceSheetName?: string | undefined
  }[] = [],
): SheetRedactionState[] {
  return callGateway(
    'moveMarks',
    [states, { renames, removals, additions }, structuralOps],
    RedactionError,
  )
}

/**
 * The marks a package records, read the way every reader of them reads: the
 * part when it parses, the copy in the defined names when the part is missing
 * or damaged. `readPart` answers undefined for a package without the part; a
 * read that fails counts as a damaged part.
 *
 * Throws when neither copy can answer. An empty copy in the defined names
 * beside a damaged part is not "no marks": the part recorded something.
 */
export async function readRedactionRecord(
  readPart: () => Promise<string | undefined>,
  workbookXml: string,
): Promise<SheetRedactionState[]> {
  let damage: string | null = null
  try {
    const text = await readPart()
    if (text !== undefined) return parseRedactionPart(text)
  } catch (err) {
    damage = err instanceof Error ? err.message : String(err)
  }
  const mirrored = parseRedactionNameMirror(
    workbookXml,
    parseSheetElements(workbookXml).map((sheet) => sheet.name),
  )
  if (damage !== null && mirrored.length === 0) throw new RedactionError(damage)
  return mirrored
}

/**
 * The marks of the package itself, for a save that has to move them without
 * having been given them; null when the package records none.
 *
 * A caller that does not know the marks (the editor until its read of the
 * part finishes, any tool that never reads it) used to leave them where they
 * were while the same save moved the cells: the hidden value became readable
 * one row down and its neighbour was hidden instead. The gateway is the one
 * place every save passes through, so it reads the record here. When it
 * cannot, the save is refused: writing the moved cells under marks nobody can
 * place would publish them. The wording is matched by the sheet editor's
 * SAVE_ERROR_PATTERNS.
 */
export async function recordedRedactionStates(
  pkg: Pick<RedactionPackage, 'has' | 'readText'>,
  workbookXml: string,
): Promise<SheetRedactionState[] | null> {
  let recorded: SheetRedactionState[]
  try {
    recorded = await readRedactionRecord(
      async () =>
        (await pkg.has(REDACTION_PART_PATH)) ? pkg.readText(REDACTION_PART_PATH) : undefined,
      workbookXml,
    )
  } catch (err) {
    throw new RedactionError(
      'The record of the cells hidden from AI cannot be read, so this save cannot move rows, ' +
        'columns or sheets: the hidden cells would no longer be covered. Undo the row, column ' +
        `and sheet changes and save again. (${err instanceof Error ? err.message : String(err)})`,
    )
  }
  return recorded.some((state) => state.marks.length > 0) ? recorded : null
}

export async function applyRedactionPart(
  pkg: RedactionPackage,
  touchedEntries: Set<string>,
  states: readonly SheetRedactionState[],
): Promise<void> {
  const entries: Record<string, string> = {}
  const exists = await pkg.has(REDACTION_PART_PATH)
  if (exists) entries[REDACTION_PART_PATH] = ''
  if (!exists && states.every((state) => state.marks.length === 0)) return
  for (const path of [WORKBOOK_RELS_PATH, CONTENT_TYPES_PATH])
    entries[path] = await pkg.readText(path)
  const plan = callGateway<{
    write: [string, string][]
    add: [string, string][]
    remove: string[]
    touched: string[]
  }>('markPlan', [states, entries], RedactionError)
  for (const [path, text] of plan.write) pkg.write(path, text)
  for (const [path, text] of plan.add) pkg.add(path, text)
  for (const path of plan.remove) pkg.remove(path)
  for (const path of plan.touched) touchedEntries.add(path)
}

export const REDACTION_MIRROR_PREFIX = '_gxRedaction_'
export function applyRedactionNameMirror(
  workbookXml: string,
  states: readonly SheetRedactionState[],
  sheetOrder: readonly string[],
): string {
  return callGateway('writeMirror', [workbookXml, states, sheetOrder], RedactionError)
}

export function parseRedactionNameMirror(
  workbookXml: string,
  sheetOrder: readonly string[],
): SheetRedactionState[] {
  return callGateway('readMirror', [workbookXml, sheetOrder], RedactionError)
}
