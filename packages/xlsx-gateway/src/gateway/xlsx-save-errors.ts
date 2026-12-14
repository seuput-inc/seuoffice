/// The error classes of the save planner's refusals. The planner is Rust
/// (crates/xlsx-save-planner) and refuses with a message and the stage that
/// refused; the TypeScript planner threw a class per stage, which callers and
/// the renderer's tests tell apart. A message names its class here: the start
/// and fixed words of each message the planner refuses with. A message more
/// than one stage refuses with takes the class of the stage that refused.
///
/// Generated from the throw sites of the TypeScript planner it replaced; a new
/// refusal in the Rust planner adds its row here, or reaches callers as Error.
import { CellImageSaveError } from './xlsx-cell-image-add'
import { CfEditError } from './xlsx-cf'
import { ChartEditError } from './xlsx-chart'
import { DefinedNameError } from './xlsx-defined-names'
import { VisualAddError } from './xlsx-drawing-add'
import { VisualEditError } from './xlsx-drawing-edit'
import { DvEditError } from './xlsx-dv'
import { FilterEditError } from './xlsx-filter'
import { HyperlinkEditError } from './xlsx-hyperlinks'
import { NoteEditError } from './xlsx-notes'
import { PageSetupError } from './xlsx-page-setup'
import { PivotParseError } from './xlsx-pivot'
import { PivotAddError } from './xlsx-pivot-add'
import { PivotExpandError } from './xlsx-pivot-expand'
import { SheetProtectionError } from './xlsx-protection'
import { RedactionError } from './xlsx-redaction'
import { SheetEditError } from './xlsx-sheets'
import { SlicerAddError } from './xlsx-slicer'
import { SparklineAddError } from './xlsx-sparkline'
import { StructuralShiftError } from './xlsx-structure'
import { TableAddError } from './xlsx-table-add'
import { TableEditError } from './xlsx-table-edit'
import { ThemeStateError } from './xlsx-theme'
import { MalformedXmlError } from './xlsx-xml-scan'

type ErrorClass = new (message: string) => Error

/// Each class and the messages it is thrown with.
const MESSAGES: readonly (readonly [ErrorClass, readonly RegExp[]])[] = [
  [
    CellImageSaveError,
    [
      /^rdrichvaluestructure\.xml is malformed\.$/,
      /^rdrichvalue\.xml is malformed\.$/,
      /^xl\/metadata\.xml is malformed\.$/,
      /^Invalid cell address: [\s\S]*$/,
      /^Worksheet has no sheetData element\.$/,
    ],
  ],
  [
    CfEditError,
    [
      /^Worksheet has no closing element\.$/,
      /^A conditional-formatting rule has no ranges\.$/,
      /^Unsupported conditional-formatting rule type "[\s\S]*"\.$/,
      /^A number rule needs an operator\.$/,
      /^A number rule needs finite values\.$/,
      /^Unsupported text operator "[\s\S]*"\.$/,
      /^A top\/bottom rule needs a rank value\.$/,
      /^Average rule operator "[\s\S]*" cannot be saved\.$/,
      /^A formula rule needs a formula\.$/,
      /^Date-occurring rules cannot be saved yet\.$/,
      /^Unsupported highlight rule "[\s\S]*"\.$/,
      /^A color scale needs at least two stops\.$/,
      /^A data bar rule has no configuration\.$/,
      /^An icon set needs at least two thresholds\.$/,
      /^Mixed icon sets are extended-format-only and cannot be saved\.$/,
      /^The "[\s\S]*" icon set cannot be saved to xlsx\.$/,
      /^Custom icon orderings are extended-format-only and cannot be saved\.$/,
      /^Unsupported threshold type "[\s\S]*"\.$/,
      /^A [\s\S]* threshold needs a finite value\.$/,
      /^The [\s\S]* color "[\s\S]*" cannot be saved\.$/,
    ],
  ],
  [
    ChartEditError,
    [
      /^Chart has no value axis\.$/,
      /^Chart axis is missing its position element\.$/,
      /^Only bar, line, and area charts support stacking\.$/,
      /^Chart has no axes for a stacking edit\.$/,
      /^Chart value axis has no scaling element\.$/,
      /^Only bar charts have a gap width\.$/,
      /^This chart has no series\.$/,
      /^Only doughnut charts have a hole size\.$/,
      /^Only pie and doughnut charts support [\s\S]*\.$/,
      /^This chart type does not support series replacement\.$/,
      /^Replacing series on a [\s\S]* is not supported\.$/,
      /^Only bar \+ line combos support series replacement\.$/,
      /^Chart part has no plot area\.$/,
      /^This chart has series axes this edit cannot rebuild\.$/,
      /^Combo chart is missing its primary axes\.$/,
      /^This chart has more axes than this edit can rebuild\.$/,
      /^This chart type does not support data labels\.$/,
      /^This chart has no series to label\.$/,
      /^Chart has no [\s\S]* axis\.$/,
      /^Chart series is missing idx\/order structure\.$/,
      /^Chart series has no value element\.$/,
      /^Chart has no series with index [\s\S]*\.$/,
      /^Chart part has no c:chart element\.$/,
      /^This chart type cannot be converted\.$/,
      /^Only bar, line, and area combos can be converted\.$/,
      /^Converting a [\s\S]* is not supported\.$/,
      /^This chart has no series to convert\.$/,
      /^This chart has no axes to convert\.$/,
      /^This combo has series axes this conversion cannot keep\.$/,
      /^This combo has axes this conversion cannot keep\.$/,
      /^Chart series has no data element to anchor a point\.$/,
    ],
  ],
  [
    DefinedNameError,
    [
      /^The name "[\s\S]*" also exists in a form the editor cannot model — saving would duplicate it\.$/,
      /^The name "[\s\S]*" is defined twice\.$/,
      /^workbook\.xml has no sheets element\.$/,
      /^"[\s\S]*" is not a valid defined name\.$/,
      /^Names starting with "_xlnm" are reserved by Excel\.$/,
      /^Defined-name edits cannot be saved together with row\/column or sheet changes — save one of them first\.$/,
    ],
  ],
  [
    VisualAddError,
    [
      /^A visual addition carries exactly one of chart, shape, or image\.$/,
      /^[\s\S]* already has a drawing element but no drawing rel\.$/,
      /^[\s\S]* has no closing worksheet tag\.$/,
      /^[\s\S]* is not a spreadsheet drawing part\.$/,
      /^[\s\S]* is not a relationships part\.$/,
      /^\[Content_Types\]\.xml is malformed\.$/,
    ],
  ],
  [
    VisualEditError,
    [
      /^Workbook is missing [\s\S]*\.$/,
      /^Duplicate edits target the same drawing anchor\.$/,
      /^Drawing anchor #[\s\S]* was not found — the file may have changed\.$/,
      /^The drawing is missing its relationships part\.$/,
      /^One drawing relationship is used by incompatible visuals\.$/,
      /^The deleted [\s\S]* has no drawing relationship\.$/,
      /^The deleted [\s\S]* uses an unsupported drawing relationship \([\s\S]*\)\.$/,
      /^The deleted [\s\S]* relationship could not be removed safely\.$/,
      /^The deleted chart relationship has an invalid package target\.$/,
      /^The chart carries an unsupported relationship \([\s\S]*\) — deletion aborted\.$/,
      /^This graphic frame is not a chart — deleting it is not supported\.$/,
      /^This visual uses an absolute anchor — moving it is not supported\.$/,
      /^Drawing anchor has no from marker — moving it is not supported\.$/,
      /^Drawing anchor has no to marker — moving it is not supported\.$/,
      /^Drawing anchor has no frame extent — resizing it is not supported\.$/,
      /^Drawing anchor has no frame transform — rotating it is not supported\.$/,
      /^Drawing anchor has no non-visual properties element\.$/,
      /^Only two-cell anchors carry a placement mode\.$/,
      /^Only standalone shapes can be repainted\.$/,
      /^Drawing shape has no spPr — repainting it is not supported\.$/,
    ],
  ],
  [
    DvEditError,
    [
      /^Worksheet has no closing element\.$/,
      /^A data-validation rule has no ranges\.$/,
      /^Multi-select list rules are Univer-only and cannot be saved to xlsx — delete the rule before saving\.$/,
      /^Unsupported data-validation type "[\s\S]*"\.$/,
      /^Unsupported data-validation operator "[\s\S]*"\.$/,
      /^The data-validation extension element is malformed\.$/,
      /^Unsupported data-validation error style "[\s\S]*"\.$/,
      /^Data-validation date "[\s\S]*" is before 1900, which Excel cannot store\.$/,
      /^A data-validation range lies outside the worksheet grid\.$/,
    ],
  ],
  [
    FilterEditError,
    [
      /^A filter column falls outside its table and cannot be saved\.$/,
      /^A filter column falls outside its range and cannot be saved\.$/,
      /^Filter condition "[\s\S]*" cannot be saved as XLSX yet\.$/,
      /^Worksheet has no sheetData element\.$/,
      /^The filter range overlaps Excel table [\s\S]* without sitting inside it — filter within the table, or clear the table first\.$/,
    ],
  ],
  [
    SlicerAddError,
    [
      /^Slicer changes cannot be saved together with sheet management changes — save the slicers first\.$/,
      /^Slicer pivot part [\s\S]* is missing from the workbook\.$/,
      /^Pivot part [\s\S]* has no pivot table name\.$/,
      /^Pivot part [\s\S]* is not hosted by any worksheet\.$/,
      /^Sheet [\s\S]* carries no usable sheetId\.$/,
      /^The workbook does not list a sheet for [\s\S]*\.$/,
      /^Pivot part [\s\S]* has no cacheId\.$/,
      /^No pivotCacheDefinition carries cacheId [\s\S]*\.$/,
      /^Pivot cache definition [\s\S]* is malformed\.$/,
      /^A slicer ext element is malformed\.$/,
      /^The host element is malformed\.$/,
      /^The workbook part is malformed\.$/,
      /^Slicer host worksheet [\s\S]* is missing\.$/,
      /^A removed slicer cache cannot also be written in the same save\.$/,
    ],
  ],
  [
    SheetEditError,
    [
      /^[\s\S]* is too large to load — duplicating "[\s\S]*" cannot be saved\.$/,
      /^Sheet "[\s\S]*" was not found in the workbook\.$/,
      /^Sheet "[\s\S]*" cannot be renamed and removed in one save\.$/,
      /^Two sheets would end up with the same name — aborted\.$/,
      /^Another sheet's formulas reference "[\s\S]*" — deleting it is not allowed\.$/,
      /^A chart reads its data from "[\s\S]*" — deleting it is not allowed\.$/,
      /^A workbook defined name references "[\s\S]*" — deleting it is not allowed\.$/,
      /^A pivot table reads its source data from "[\s\S]*" — deleting it is not allowed\.$/,
      /^Another sheet's formulas use table "[\s\S]*" on "[\s\S]*" — deleting it is not allowed\.$/,
      /^A workbook defined name uses table "[\s\S]*" on "[\s\S]*" — deleting it is not allowed\.$/,
      /^[\s\S]* references "[\s\S]*" but is too large to rewrite — renaming this sheet cannot be saved\.$/,
      /^Sheet name "[\s\S]*" must be 1-31 characters long\.$/,
      /^Sheet name "[\s\S]*" contains a forbidden character \(\\ \/ \? \* \[ \] :\)\.$/,
      /^Sheet name "[\s\S]*" cannot start or end with an apostrophe\.$/,
      /^Sheet "[\s\S]*" is renamed while a new sheet takes its old name in the same save — save with the new sheet under another name first, then rename it\.$/,
      /^Sheet "[\s\S]*" carries charts, images, tables, or comments — duplicating it is not supported yet\.$/,
      /^Sheet "[\s\S]*" has sheet-scoped defined names — duplicating it is not supported yet\.$/,
      /^Sheet "[\s\S]*" was not found for a visibility change\.$/,
      /^The sheet order does not match the final sheet set\.$/,
      /^A workbook needs at least one visible sheet\.$/,
      /^The workbook has no \[Content_Types\]\.xml Types element\.$/,
      /^The workbook has no relationships part\.$/,
      /^Sheet "[\s\S]*" carries [\s\S]* — deleting it is not supported yet\.$/,
    ],
  ],
  [
    StructuralShiftError,
    [
      /^A pivot table reads its source data from "[\s\S]*" — row\/column changes there cannot be saved\.$/,
      /^[\s\S]* is too large to rewrite — rows\/columns cannot shift here\.$/,
      /^Worksheet has no sheetData element\.$/,
      /^Merging cells over table "[\s\S]*" is not supported\.$/,
      /^Deleting all columns of table "[\s\S]*" is not supported — delete the table first\.$/,
      /^Table "[\s\S]*" has [\s\S]* column entries for [\s\S]* columns — aborted\.$/,
      /^An Excel table part has no readable ref — aborted\.$/,
      /^Deleting the header row of table "[\s\S]*" is not supported\.$/,
      /^Deleting the totals row of table "[\s\S]*" is not supported\.$/,
      /^Deleting these rows would leave table "[\s\S]*" without data rows — not supported\.$/,
      /^Moving the header row of table "[\s\S]*" is not supported\.$/,
      /^Moving the totals row of table "[\s\S]*" is not supported\.$/,
      /^A row move has a target inside the moved block — aborted\.$/,
      /^The shared formula in [\s\S]* would reference cells outside the sheet — aborted\.$/,
      /^A range partially overlaps the moved rows — the move cannot be saved\.$/,
      /^sheetData holds content other than rows — move aborted\.$/,
      /^Deletion would remove a shared formula anchor — aborted\.$/,
      /^A shared formula anchor overlaps the moved rows — the move cannot be saved\.$/,
      /^A formula references the deleted range \([\s\S]*\) — deletion aborted\.$/,
    ],
  ],
  [HyperlinkEditError, [/^Worksheet has no closing element\.$/]],
  [
    NoteEditError,
    [
      /^No free part name for the comments part\.$/,
      /^Worksheet has no closing element\.$/,
      /^[\s\S]* is not a VML drawing\.$/,
    ],
  ],
  [
    PageSetupError,
    [
      /^Worksheet has no closing element\.$/,
      /^Worksheet has no root element\.$/,
      /^Worksheet has no sheetData element\.$/,
      /^Worksheet lost its sheetView element\.$/,
      /^Sheet "[\s\S]*" was not found in the workbook\.$/,
      /^workbook\.xml has no sheets section\.$/,
      /^Invalid print titles "[\s\S]*"\.$/,
      /^Invalid print area "[\s\S]*"\.$/,
    ],
  ],
  [
    PivotAddError,
    [
      /^Pivot name "[\s\S]*" is already taken in this workbook\.$/,
      /^Source sheet "[\s\S]*" not found in workbook\.xml\.$/,
      /^Relationship [\s\S]* not found\.$/,
      /^Pivot "[\s\S]*" references a field outside its source\.$/,
      /^Pivot "[\s\S]*" has an inconsistent report filter\.$/,
      /^Pivot "[\s\S]*" has an invalid calculated field\.$/,
      /^Pivot "[\s\S]*" has a bad calculated-field formula: [\s\S]*$/,
      /^Pivot "[\s\S]*" with a column field supports exactly one values entry\.$/,
      /^Pivot "[\s\S]*" has a missing base field\.$/,
      /^Pivot "[\s\S]*" has a base field outside the row\/column dimensions\.$/,
      /^Pivot "[\s\S]*" has a missing base item\.$/,
      /^Pivot "[\s\S]*" has [\s\S]* [\s\S]* levels but no per-level items\/lines\.$/,
      /^Pivot "[\s\S]*" has an inconsistent [\s\S]* line\.$/,
      /^Pivot "[\s\S]*" has an invalid field grouping\.$/,
      /^Pivot "[\s\S]*" has an invalid pivot filter\.$/,
      /^Pivot "[\s\S]*" has an out-of-range hidden item\.$/,
      /^Pivot "[\s\S]*" has [\s\S]* field names for a [\s\S]*-column source\.$/,
      /^xl\/workbook\.xml is malformed\.$/,
    ],
  ],
  [
    PivotExpandError,
    [
      /^Cannot parse cell address "[\s\S]*"\.$/,
      /^Cannot parse area ref "[\s\S]*"\.$/,
      /^Pivot "[\s\S]*" cannot change its top-left cell during refresh\.$/,
      /^Pivot expansion needs a resolved worksheet path\.$/,
      /^Pivot expansion into [\s\S]* conflicts with existing worksheet content\. Clear the area first or move the pivot\.$/,
      /^The pivot table definition is missing its name or cacheId\.$/,
      /^The pivot cache definition is missing its records relationship\.$/,
      /^The pivot [\s\S]* has [\s\S]*, which a layout edit cannot preserve\. Re-create the pivot after changing its layout\.$/,
    ],
  ],
  [
    PivotParseError,
    [
      /^pivotCacheDefinition part has no root element\.$/,
      /^pivotTable part has no location element\.$/,
      /^pivotTable location has no ref\.$/,
    ],
  ],
  [
    SheetProtectionError,
    [
      /^This sheet is protected with a password — removing its protection is not supported\.$/,
      /^Worksheet has no sheetData element\.$/,
      /^The workbook structure is protected with a password — removing its protection is not supported\.$/,
      /^Workbook has no sheets element\.$/,
      /^This sheet has password- or permission-protected edit ranges — editing them is not supported\.$/,
    ],
  ],
  [
    RedactionError,
    [
      /^[\s\S]* is not valid JSON — refusing to save, because reading it as "no withheld cells" would reveal the values it records\. \([\s\S]*\)$/,
      /^[\s\S]* must hold an object\.$/,
      /^[\s\S]* has version [\s\S]*, but this version of SeuOffice only understands [\s\S]*\. Refusing to save\.$/,
      /^[\s\S]* has no "sheets" array\.$/,
      /^[\s\S]* sheets\[[\s\S]*\] is not an object\.$/,
      /^[\s\S]* sheets\[[\s\S]*\] has no sheet name\.$/,
      /^[\s\S]* sheet "[\s\S]*" has no "marks" array\.$/,
      /^[\s\S]* is not an object\.$/,
      /^[\s\S]* has an invalid "startRow"\.$/,
      /^[\s\S]* has an invalid "endRow"\.$/,
      /^[\s\S]* has an invalid "startColumn"\.$/,
      /^[\s\S]* has an invalid "endColumn"\.$/,
      /^[\s\S]* ends before it starts\.$/,
      /^[\s\S]* has no label\. The label is what the model reads\.$/,
      /^The record of the cells hidden from AI cannot be read, so this save cannot move rows, columns or sheets: the hidden cells would no longer be covered\. Undo the row, column and sheet changes and save again\. \([\s\S]*\)$/,
      /^The package part has no [\s\S]* element\.$/,
      /^Defined name "[\s\S]*" does not hold a redaction mirror this version can read — refusing to open the workbook as if nothing were withheld\. \([\s\S]*\)$/,
      /^[\s\S]* does not hold a redaction mirror\.$/,
      /^[\s\S]* holds mirror version [\s\S]*, but this version of SeuOffice only understands [\s\S]*\. Refusing to open the workbook\.$/,
      /^[\s\S]* has no sheet position\.$/,
      /^[\s\S]* names sheet position [\s\S]*, but the workbook has [\s\S]* sheet\(s\) — the mirror and the file disagree about their shape\.$/,
      /^[\s\S]* is not a cell corner\.$/,
    ],
  ],
  [
    SparklineAddError,
    [
      /^"[\s\S]*" is not a #RRGGBB color\.$/,
      /^"[\s\S]*" is outside the worksheet grid\.$/,
      /^The sparkline ext element is malformed\.$/,
      /^Worksheet has no closing element\.$/,
      /^[\s\S]* already has a sparkline\.$/,
    ],
  ],
  [
    TableAddError,
    [
      /^Table name "[\s\S]*" is already taken in this workbook\.$/,
      /^"[\s\S]*" is not a valid table name\.$/,
      /^Table "[\s\S]*" lies outside the worksheet grid\.$/,
      /^Table "[\s\S]*" needs a header row plus at least one data row\.$/,
      /^Table "[\s\S]*" spans [\s\S]* columns but has [\s\S]* column names\.$/,
      /^Table "[\s\S]*" has a blank column name\.$/,
      /^Table "[\s\S]*" has duplicate column name "[\s\S]*"\.$/,
      /^Table name "[\s\S]*" collides with a defined name in the workbook\.$/,
      /^Table "[\s\S]*" overlaps an existing table \([\s\S]*\)\.$/,
      /^Table "[\s\S]*" overlaps the sheet auto-filter \([\s\S]*\) — clear it first\.$/,
      /^Table "[\s\S]*" overlaps merged cells \([\s\S]*\) — unmerge them first\.$/,
      /^The worksheet part is malformed\.$/,
      /^Unsupported range reference "[\s\S]*" in the workbook\.$/,
    ],
  ],
  [
    TableEditError,
    [
      /^Table "[\s\S]*" was not found on its worksheet\.$/,
      /^Table part [\s\S]* is malformed\.$/,
      /^Table part [\s\S]* has no ref\.$/,
      /^Table "[\s\S]*" needs at least one data row beside its header and totals rows\.$/,
      /^"[\s\S]*" is not a valid table name\.$/,
      /^Table name "[\s\S]*" is already taken in this workbook\.$/,
      /^Table "[\s\S]*" would overlap table [\s\S]*\.$/,
      /^Table "[\s\S]*" would overlap merged cells \([\s\S]*\) — unmerge them first\.$/,
      /^Table "[\s\S]*" has no tableColumns\.$/,
      /^Table "[\s\S]*" spans [\s\S]* columns but lists [\s\S]* column names\.$/,
      /^Table "[\s\S]*" spans [\s\S]* columns but has [\s\S]* column names\.$/,
      /^Table "[\s\S]*" has a blank column name\.$/,
      /^Table "[\s\S]*" has duplicate column name "[\s\S]*"\.$/,
    ],
  ],
  [
    ThemeStateError,
    [
      /^A theme palette needs 12 colors\.$/,
      /^Theme color [\s\S]* is not a valid #RRGGBB value\.$/,
      /^The theme has no [\s\S]* color scheme slot\.$/,
      /^The theme has no font scheme to rewrite\.$/,
    ],
  ],
  [MalformedXmlError, [/^not well-formed XML$/]],
]

/// The classes a stage of the planner throws (`PlanError::stage`).
const STAGES: Readonly<Record<string, readonly ErrorClass[]>> = {
  structure: [StructuralShiftError],
  sheets: [SheetEditError],
  charts: [ChartEditError],
  drawings: [VisualAddError, VisualEditError, CellImageSaveError],
  notes: [NoteEditError],
  tables: [TableAddError, TableEditError],
  filters: [FilterEditError],
  sparklines: [SparklineAddError],
  conditionalFormats: [CfEditError],
  validations: [DvEditError],
  hyperlinks: [HyperlinkEditError],
  sheetProtection: [SheetProtectionError],
  pageSetup: [PageSetupError],
  pivotRefresh: [PivotExpandError, PivotParseError],
  pivotAdditions: [PivotAddError, PivotParseError, PivotExpandError],
  slicers: [SlicerAddError],
  redaction: [RedactionError],
  workbook: [DefinedNameError, ThemeStateError, SheetProtectionError],
}

/// The error the TypeScript planner threw for a refusal of `stage`. `request`
/// tells a table addition from a table edit, which refuse with the same words.
export function planRefusal(
  stage: string,
  message: string,
  request: Readonly<Record<string, unknown>>,
): Error {
  let candidates = MESSAGES.filter(([, patterns]) =>
    patterns.some((pattern) => pattern.test(message)),
  ).map(([Class]) => Class)
  if (candidates.length > 1) {
    const staged = candidates.filter((Class) => STAGES[stage]?.includes(Class))
    if (staged.length > 0) candidates = staged
  }
  if (candidates.includes(TableAddError) && candidates.includes(TableEditError)) {
    const edits = request.tableEdits
    candidates = [Array.isArray(edits) && edits.length > 0 ? TableEditError : TableAddError]
  }
  const Class = candidates[0]
  return Class === undefined ? new Error(message) : new Class(message)
}
