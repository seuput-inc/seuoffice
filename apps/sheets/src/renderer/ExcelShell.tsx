import type { IFunctionInfo } from '@univerjs/engine-formula'
import { Suspense, lazy, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { platformShortcuts } from '@seuoffice/i18n'
import {
  AiMark,
  Dropdown,
  SHAPE_GALLERY_GROUPS,
  ShapePreview,
  useDismissablePopover,
  useRibbonCollapse,
  aiPanelInitiallyOpen,
  aiSubscriptionText,
  familyForTypedName,
  fontFamilyLabel,
  matchesFontQuery,
  rememberAiPanelOpen,
  useAiSidebarEnabled,
  autoSaveOffered,
  webAiOff,
  webViewMode,
  type AiTokenUsageView,
  type DriveAttachPicked,
  type OnTemplateSkill,
  type SkillUse,
  RibbonTabStrip,
  type AiComposerDocs,
} from '@seuoffice/ui'

import {
  BorderAllIcon,
  BorderBottomIcon,
  BorderLeftIcon,
  BorderNoneIcon,
  BorderOuterIcon,
  BorderRightIcon,
  BorderThickOuterIcon,
  BorderTopIcon,
  CaretIcon,
  RIBBON_GLYPH_ICONS,
  RedoIcon,
  SaveAsIcon,
  SaveIcon,
  UndoIcon,
} from './ribbon-icons'
import { sheetContextMenuAction } from './sheet-context-menu'
import { odsConversionNoticeText, type OdsConversionNotice } from './ods-import'
import { useAiDock } from './ai/use-ai-dock'

import { ColorDropdown } from './ColorDropdown'
const FormatCellsDialog = lazy(() =>
  import('./FormatCellsDialog').then((m) => ({ default: m.FormatCellsDialog })),
)
import type { SheetPasswordHash } from '@seuoffice/xlsx-gateway/gateway/xlsx-protection-hash'

const AllowEditRangesDialog = lazy(() =>
  import('./AllowEditRangesDialog').then((m) => ({ default: m.AllowEditRangesDialog })),
)
const ProtectSheetDialog = lazy(() =>
  import('./ProtectSheetDialog').then((m) => ({ default: m.ProtectSheetDialog })),
)
import type { SheetProtectionAllow } from '@seuoffice/xlsx-gateway/gateway/xlsx-protection'
const GoToDialog = lazy(() => import('./GoToDialog').then((m) => ({ default: m.GoToDialog })))
const QueriesDialog = lazy(() =>
  import('./QueriesDialog').then((m) => ({ default: m.QueriesDialog })),
)
import { SheetTabContextMenu } from './SheetTabContextMenu'
import type { SheetTabActions } from './sheet-tab-actions'
const PasteSpecialDialog = lazy(() =>
  import('./PasteSpecialDialog').then((m) => ({ default: m.PasteSpecialDialog })),
)
import {
  PASTE_SPECIAL_OPEN_SHELL_COMMAND,
  type PasteSpecialOptions,
  type PasteSpecialSource,
} from './paste-special'
import { COLOR_SCHEMES, FONT_SCHEMES, THEME_PRESETS } from './themes'
import { getLang, useI18n, type StringKey } from './i18n/locale'
import { RibbonScrollCues } from './ribbon-scroll-cues'
import type { DefinedNameAction, DefinedNameRow } from './NameManagerDialog'
const NameManagerDialog = lazy(() =>
  import('./NameManagerDialog').then((m) => ({ default: m.NameManagerDialog })),
)
import {
  NUMBER_FORMAT_LABEL,
  categoryOptionForPattern,
  numberFormatCategories,
} from './number-format'
import { setContextMenuCommandSink, registerPasteSpecialOpener } from './cell-context-menu'
import { ribbonCommandAllowed } from './sheet-protection'
import { numberFormatLabel, type SelectionFormat } from './selection-format'
import { fontFamilyGroups, useSystemFontFamilies } from './system-fonts'
import {
  isFormulaBarKeyTarget,
  isGridKeyTarget,
  shouldInterceptClearSelection,
  captureHistoryShortcut,
} from './clear-selection-keyboard'
import { normalizeGridShortcut } from '../shared/shortcut-key'
import {
  accountingStyle,
  COMMA_STYLE,
  PERCENT_STYLE,
  ribbonCurrencySymbol,
  ribbonDatePattern,
} from './excel-format-shortcuts'
import { isModalOpen, resolveGlobalShortcut } from './global-shortcuts'
import { scrollRibbonOnWheel } from './ribbon-wheel'

import type { ChartSeriesVisualState } from '@seuoffice/xlsx-gateway/domain/chart-visual'
import type { ChangePlan } from '@seuoffice/xlsx-gateway/domain/workbook.types'
import type {
  AttachmentMeta,
  WorkbookConnection as QueryConnection,
  WorkbookQueriesResult,
} from '../shared/desktop-api'
import type {
  AiChatMessage,
  AiProposalPanel,
  AiPanelProject,
  AiPanelSubscription,
} from './ai/AiChatPanel'
const AiChatPanel = lazy(() => import('./ai/AiChatPanel').then((m) => ({ default: m.AiChatPanel })))
import type { PivotCreateRequest, PivotField, OoXmlPivotConfig } from './PivotDialog'
const PivotDialog = lazy(() => import('./PivotDialog').then((m) => ({ default: m.PivotDialog })))
const PivotFieldPane = lazy(() =>
  import('./PivotFieldPane').then((m) => ({ default: m.PivotFieldPane })),
)
import type { PivotEditSeed } from './pivot-actions'
import {
  modelToConfig,
  validatePivotModel,
  type PivotLayoutModel,
  type PivotModelError,
} from './pivot-field-model'
import type { GoalSeekResult } from './goal-seek'
const GoalSeekDialog = lazy(() =>
  import('./GoalSeekDialog').then((m) => ({ default: m.GoalSeekDialog })),
)
import type { DataTableInput, DataTableOutcome } from './data-table'
const DataTableDialog = lazy(() =>
  import('./DataTableDialog').then((m) => ({ default: m.DataTableDialog })),
)
import type { FillSeriesOptions, FillSeriesType } from './fill-series'
import type { FillSeriesContext } from './fill-series-apply'
const FillSeriesDialog = lazy(() =>
  import('./FillSeriesDialog').then((m) => ({ default: m.FillSeriesDialog })),
)
import {
  registerFxButtonOpener,
  type FunctionArgumentsHost,
  type FunctionTarget,
} from './function-arguments-runtime'
const InsertFunctionFlow = lazy(() =>
  import('./InsertFunctionFlow').then((m) => ({ default: m.InsertFunctionFlow })),
)
import type { SubtotalConfig } from './SubtotalDialog'
const SubtotalDialog = lazy(() =>
  import('./SubtotalDialog').then((m) => ({ default: m.SubtotalDialog })),
)
const ConsolidateDialog = lazy(() =>
  import('./ConsolidateDialog').then((m) => ({ default: m.ConsolidateDialog })),
)
import type { ConsolidateConfig } from './consolidate'
import type { HeaderFooterResult } from './HeaderFooterDialog'
const HeaderFooterDialog = lazy(() =>
  import('./HeaderFooterDialog').then((m) => ({ default: m.HeaderFooterDialog })),
)
import type { PrintPreviewHost } from './page-layout-actions'
const PrintDialog = lazy(() => import('./PrintDialog').then((m) => ({ default: m.PrintDialog })))
import type { HeaderFooterParts } from './edit-journal'
import { DialogFrame } from './DialogFrame'
import type { SelectedTableRibbon } from './table-design-actions'
import type { TableOptionKey } from './table-design'
import { builtinTablePalette, tableStyleNames, type TableStyleFamily } from './table-styles'
import { STATUS_BAR_FUNCS, type StatusBarFunc } from './status-bar-stats'
import {
  DEFAULT_QUICK_ACCESS,
  QUICK_ACCESS_CATALOG,
  QUICK_ACCESS_MAX_ITEMS,
  QUICK_ACCESS_STORAGE_KEY,
  moveQuickAccess,
  parseQuickAccess,
  quickAccessDigit,
  quickAccessItem,
  quickAccessSlotForKey,
  readQuickAccess,
  toggleQuickAccess,
  writeQuickAccess,
  type QuickAccessBuiltin,
} from './quick-access'
import { SHEET_ZOOM_MAX, SHEET_ZOOM_MIN, clampZoomPercent } from './zoom-range'
const ZoomDialog = lazy(() => import('./ZoomDialog').then((m) => ({ default: m.ZoomDialog })))
import { blockEditingInput } from './web-view-input'
import type { NoticeData } from './toast-bus'

/** the web embed opened the page only to read: no ribbon, and the AI panel stays closed at start */
const WEB_VIEW = webViewMode()
if (WEB_VIEW) blockEditingInput()
/** the web embed's host offers no AI: no panel and no AI button */
const WEB_AI_OFF = webAiOff()

/// The font buttons format the characters selected in the cell editor; not
/// taking focus on press (as Excel's ribbon does) keeps that selection and
/// lets typing carry on in the cell after a click.
function keepCellEditorFocus(event: { preventDefault(): void }): void {
  event.preventDefault()
}

// No File tab: file commands live in the macOS
// application menu (File → Open/Save/Save As) and the toolbar icons.
const ribbonTabs = ['Home', 'Insert', 'Page Layout', 'Formulas', 'Data', 'Review', 'View'] as const

/// 'Chart Design' is contextual: it exists only while a chart is selected,
/// and appears without stealing the active tab.
type RibbonTab =
  (typeof ribbonTabs)[number] | 'Chart Design' | 'Table Design' | 'Shape Format' | 'Picture Format'
const CONTEXTUAL_TABS: readonly RibbonTab[] = [
  'Chart Design',
  'Table Design',
  'Shape Format',
  'Picture Format',
]

// Internal values keep English ids (=== matching, state values unchanged);
// translated only for display
const TAB_LABEL: Record<RibbonTab, StringKey> = {
  Home: 'appTabHome',
  Insert: 'appTabInsert',
  'Page Layout': 'appTabPageLayout',
  Formulas: 'appTabFormulas',
  Data: 'appTabData',
  Review: 'appTabReview',
  View: 'appTabView',
  'Chart Design': 'appTabChartDesign',
  'Shape Format': 'appTabShapeFormat',
  'Table Design': 'appTabTableDesign',
  'Picture Format': 'appTabPictureFormat',
}

/// Paint of the selected editable shape; `'none'` is an explicit no fill/line.
export interface SelectedShapeRibbon {
  readonly fillColor: string | undefined
  readonly lineColor: string | undefined
}

export interface SelectedChartRibbon {
  readonly title: string
  /// Non-null when the chart's type can be rewritten (single-plot
  /// column/bar/line/area/pie/doughnut); scatter/combo/3D keep their type.
  readonly convertible: string | null
  readonly currentType: string | null
  readonly canEdit: boolean
  readonly isPie: boolean
  readonly hasAxes: boolean
  /// Whether the save pipeline can write plot-level data labels for this
  /// chart family (scatter/radar cannot).
  readonly canLabel: boolean
  readonly seriesCount: number
  readonly categoryCount: number
  /// Current series (pending edits applied) for Switch Row/Column.
  readonly series: readonly ChartSeriesVisualState[]
  readonly legend?: string | undefined
  readonly axisTitles?:
    | {
        category?: string | null | undefined
        value?: string | null | undefined
      }
    | undefined
  readonly dataLabels?: string | undefined
  readonly grouping?: string | undefined
}

type ChartTextTarget = 'title' | 'axis-category' | 'axis-value'

const CHART_TEXT_LABELS: Record<ChartTextTarget, { heading: StringKey; command: string }> = {
  title: { heading: 'appChartTitleEl', command: 'chart-title' },
  'axis-category': { heading: 'appCategoryAxisTitle', command: 'chart-axis-cat' },
  'axis-value': { heading: 'appValueAxisTitle', command: 'chart-axis-val' },
}

/// mode=tab: embedded in the shell's tab strip, which owns the traffic
/// lights / caption buttons — the ribbon must not reserve space for them.
const IN_TAB = new URLSearchParams(window.location.search).get('mode') === 'tab'
const IS_MAC = navigator.platform.toLowerCase().includes('mac')

/// Univer's formula bar keeps its expanded state in React component state
/// with no command behind it; the fold arrow is the only way in.
function toggleFormulaBarExpand(): void {
  document
    .querySelector<HTMLElement>('[data-u-comp="formula-bar"] .univer-w-5.univer-cursor-pointer')
    ?.click()
}

/// Review > Translate targets, shown in their native names (never localized).
const TRANSLATE_LANGUAGES = [
  'English',
  '简体中文',
  '繁體中文',
  '日本語',
  '한국어',
  'Español',
  'Français',
  'Deutsch',
  'Português',
  'Русский',
  'العربية',
] as const

/// Glyph icons live in ribbon-icons.tsx, drawn to the shared icon standard
/// (24×24 canvas, 1.5px strokes, round caps/joins); unmapped glyphs render
/// as text (letterforms such as $, ?, θ, ƒx are typography, not icons).
function ToolSymbol({ symbol }: { readonly symbol: string }): React.JSX.Element {
  return (
    <span className="tool-symbol" aria-hidden="true">
      {RIBBON_GLYPH_ICONS[symbol] ?? symbol}
    </span>
  )
}

interface ExcelShellProps {
  readonly openingWorkbook: boolean
  /** F5 presentation: the grid alone, custom chrome hidden */
  readonly presenting: boolean
  readonly prompt: string
  readonly preview: ChangePlan | null
  /** the last AI run's edits held for review (Accept / Reject) */
  readonly aiProposal: AiProposalPanel
  readonly selectionFormat: SelectionFormat | null
  readonly formatPainterActive: boolean
  /// True when the workbook has any cell content (the one-click AI action
  /// buttons are greyed out on an empty sheet).
  readonly sheetHasContent: boolean
  /// true while the real LLM agent is running (composer disabled meanwhile).
  readonly aiBusy: boolean
  /** tokens billed across the session, shown beside the composer */
  readonly sessionUsage?: AiTokenUsageView
  /** subscription connection as the AI panel shows it */
  readonly aiSubscription: AiPanelSubscription
  readonly chat: readonly AiChatMessage[]
  readonly historicChat?: readonly AiChatMessage[]
  /** the project folder parts of the AI panel (chip, chat menu, notices) */
  readonly aiProject?: AiPanelProject | undefined
  /** the skill card for a key a chat message carries */
  readonly renderSkillCard?: ((key: string) => ReactNode) | undefined
  /** the template flow's lines and its preview card, after the chat's messages */
  readonly skillNotes?: ReactNode
  /** a chip whose skill has a template runs in a new tab (spec 5.7) */
  readonly onTemplateSkill?: OnTemplateSkill | undefined
  /** bumped when a request was handed over to this tab: the AI panel opens */
  readonly openAiRequest?: number | undefined
  /// Chat attachments (chips + 📎 button + drag-and-drop), same structure as the
  /// docs/slides AI panels.
  readonly attachments: readonly AttachmentMeta[]
  readonly attachNotice: string | null
  readonly onPickAttachments: () => void
  /** Drive files ticked in the attach-from-Drive window */
  readonly onDrivePicked?: ((picked: DriveAttachPicked) => void | Promise<void>) | undefined
  /** the `@` document list in the AI input; absent: no list */
  readonly docMention?: AiComposerDocs | undefined
  readonly onAddAttachmentPaths: (paths: readonly string[]) => void
  readonly onAddPastedImage: (data: ArrayBuffer, ext: string) => void
  readonly onRemoveAttachment: (path: string) => void
  readonly onPromptChange: (prompt: string) => void
  /** Send the composer text, or the given instruction when provided (Retry also
   *  resends that message's original attachments and passes the failed bubble's
   *  chat index so the send replaces it in place) */
  readonly onSend: (
    instruction?: string,
    attachments?: readonly AttachmentMeta[],
    retryIndex?: number,
    skillUse?: SkillUse,
    onAdmitted?: () => void,
  ) => void
  readonly onStop: () => void
  readonly onNewChat: () => void
  readonly onUndo: (steps?: number) => void
  /// A1 notation of the selected AI scope, including an explicitly requested
  /// single cell, or null when there is no scope.
  readonly aiScopeRange: string | null
  /// Header names when that scope covers whole columns: they label the chip in
  /// place of the range, because a column is a name to the user, not a letter.
  readonly aiScopeColumns: readonly string[] | null
  /// The range above belongs to a run in flight and can no longer be dropped.
  readonly aiScopeLocked: boolean
  readonly onAiScopeDismiss: () => void
  /// Citation link in an AI answer: jumps the grid to the cited cell/range.
  readonly onAiCitation: (href: string) => void
  readonly onCommand: (command: string) => void
  /// True while Univer's in-cell editor is open (Backspace must delete
  /// characters, not clear the selection).
  readonly onIsCellEditing: () => boolean
  /// Left side of the status bar (ready / streaming / AI progress messages).
  readonly statusMessage: string
  readonly emptyCsvNotice: boolean
  /// The open document came from an .ods copy: the footer keeps saying that
  /// saving writes an .xlsx and how many formulas were kept as values.
  readonly odsNotice?: OdsConversionNotice | null
  readonly onOpenWorkbook: () => void
  readonly onDismissEmptyCsvNotice: () => void
  /// Notices that stay until each is closed, with an optional button that copies `copy`.
  readonly notices?: readonly NoticeData[]
  readonly onDismissNotice?: (notice: NoticeData) => void
  /// Zoom of the active sheet in percent, echoed by the status-bar slider.
  readonly zoomPercent: number
  /// Aggregates ticked in the status bar's right-click menu (Excel parity).
  readonly statusBarFuncs: readonly StatusBarFunc[]
  readonly onToggleStatusBarFunc: (func: StatusBarFunc) => void
  /// True when the edit journal has unsaved changes (enables the QAT Save).
  readonly canSave: boolean
  /// A read-only open (the web viewer): edit commands and edit dialogs stay shut.
  readonly readOnly?: boolean
  readonly onSave: () => void
  /// Save As remains available for a clean workbook, but requires a real
  /// file-backed session (the in-memory demo workbook has nowhere to copy).
  readonly canSaveAs: boolean
  readonly onSaveAs: () => void
  /** Ask the model for a name, then open Save As with it prefilled */
  readonly onNameWithAi: () => void
  /// QAT redo (workbook history, same path as the app menu's ⇧⌘Z); undo
  /// shares the AI panel's onUndo above.
  readonly onRedo: () => void
  /// Undo/redo stack occupancy: the QAT buttons grey out when there is nothing to apply.
  readonly canUndo: boolean
  readonly canRedo: boolean
  /// AutoSave toggle in the tab row (docs/slides parity).
  readonly autoSave: boolean
  readonly onAutoSaveChange: (on: boolean) => void
  /// Non-null while a floating chart is selected in the grid.
  readonly selectedChart: SelectedChartRibbon | null
  /// Non-null while an editable shape is selected (Shape Format tab).
  readonly selectedShape: SelectedShapeRibbon | null
  /// Kind of the selected floating picture/shape (Shape/Picture Format tab).
  readonly selectedVisualKind: 'image' | 'shape' | null
  /// Non-null while the selection sits inside a table (Table Design tab).
  readonly selectedTable: SelectedTableRibbon | null
  /// Active sheet's outlinePr echo for the Data > Group settings toggles.
  readonly outlineSummary: { below: boolean; right: boolean }
  /// Bumps after each successful Create Table; the Table Design tab activates.
  readonly tableCreatedSeq: number
  /// Default range for the Ctrl+T dialog (selection widened to its data block).
  readonly onGetCreateTableRange: () => string
  /// Column choices of the active selection, read when the Sort dialog opens.
  readonly onGetSortColumns: () => { label: string; colIndex: number }[]
  /// Effective protection of the active sheet (null = unknown / demo).
  readonly onGetSheetProtection: () => { protected: boolean; hasPassword: boolean } | null
  /// Protect Sheet dialog result; resolve to an error message or null.
  readonly onProtectSheet: (request: {
    password: string | null
    allow: SheetProtectionAllow
  }) => Promise<string | null>
  readonly onUnprotectSheet: (password: string) => Promise<string | null>
  readonly sheetTabActions: SheetTabActions | null
  /// Effective workbook structure lock (null = no file open).
  readonly onGetWorkbookProtection: () => boolean | null
  /// True when the open file is Office-encrypted with an open password this session holds.
  readonly passwordProtected: boolean
  /// Spelling preference echo (Review ▸ Proofing toggle; gates F7 / Spelling).
  readonly spellcheckOn: boolean
  readonly formulaBarVisible: boolean
  /// Cross-highlight ("reading mode") of the active row/column, echoed by the View checkbox.
  readonly crossHighlightVisible: boolean
  /// Allow-edit ranges of the active sheet, read when the dialog opens.
  readonly onGetProtectedRanges: () => {
    ranges: readonly {
      name: string
      sqref: string
      hasPassword: boolean
      password?: SheetPasswordHash
    }[]
    error: string | null
  }
  readonly onApplyProtectedRanges: (
    ranges: readonly { name: string; sqref: string; password?: string }[],
  ) => Promise<string | null> | string | null
  /// Name Manager data + actions (actions return an error message or null).
  readonly onGetDefinedNames: () => {
    names: DefinedNameRow[]
    sheets: { id: string; name: string }[]
    activeSheetId: string | null
  }
  readonly onDefinedNameAction: (action: DefinedNameAction) => string | null
  /// Subtotals use the selection; pivots pass their resolved source range.
  readonly onGetPivotFields: (sourceRange?: string) => PivotField[]
  readonly onGetSourceRange: () => string
  readonly onCreatePivot: (request: PivotCreateRequest) => string | null
  /// PivotTable Fields pane: seed of the pivot under the cursor (null = App
  /// already showed why), the apply callback, and the member list of one
  /// source field for the report-filter item picker.
  readonly onGetPivotEditSeed: () => PivotEditSeed | null
  readonly onEditPivot: (config: OoXmlPivotConfig) => string | null
  readonly onGetPivotFieldMembers: (fieldIndex: number) => string[]
  /// Identity of the pivot under the selection; the pane follows it like Excel.
  readonly pivotSelectionKey: string | null
  readonly onRefreshPivot: () => string | null
  readonly onIsSelectionInPivot: () => boolean
  readonly onGetActiveCell: () => string
  /// Value of the selection's top-left cell, read when Format Cells opens
  /// (number-format preview).
  readonly onGetAnchorValue: () => number | string | null
  /// A1 label of the active cell, echoed live by the Name Box.
  readonly activeCellA1: string
  /// Name Box / Go To jump; returns an error message, or null on success.
  readonly onGoToReference: (ref: string) => string | null
  readonly onListDefinedNames: () => readonly { name: string; ref: string }[]
  /// Data › Queries & Connections: the open workbook's connections (read-only).
  readonly onReadWorkbookQueries: () => Promise<WorkbookQueriesResult>
  readonly onReadPasteSpecialSource: () => Promise<PasteSpecialSource>
  /// Resolves to an error message, or null on success.
  readonly onPasteSpecial: (
    source: PasteSpecialSource,
    options: PasteSpecialOptions,
  ) => Promise<string | null>
  /// Function descriptions from the running formula engine (Insert Function).
  readonly onListFunctions: () => readonly IFunctionInfo[]
  readonly functionArguments: FunctionArgumentsHost
  readonly onCreateSubtotal: (config: SubtotalConfig) => string | null
  readonly onCreateConsolidate: (config: ConsolidateConfig) => string | null
  /// Prefill for the Consolidate reference input (current multi-cell selection).
  readonly onGetConsolidateDefault: () => string
  /// Header & Footer dialog OK; returns an error message, or null on success.
  readonly onApplyHeaderFooter: (result: HeaderFooterResult) => string | null
  /// Print with Preview, open while non-null.
  readonly printHost: PrintPreviewHost | null
  readonly onClosePrint: () => void
  /// Session page-layout settings of the active sheet, echoed by the Page
  /// Layout tab's controls (untouched fields show the app default).
  readonly pageLayout: PageLayoutEcho
  /// Manual-recalc mode echo for the Calculation Options menu.
  readonly calcManual: boolean
  /// The workbook's refreshable web queries.
  readonly queryConnections: readonly QueryConnection[]
  /// Formula view (sheetView/@showFormulas) of the active sheet: the sheet
  /// renders formulas instead of their values.
  readonly showFormulas: boolean
  /// Goal Seek solve; rejects with a user-facing Error message.
  readonly onGoalSeek: (setCell: string, toValue: number, byCell: string) => Promise<GoalSeekResult>
  /// Data Table (What-If) run; rejects with a user-facing Error message.
  readonly onDataTable: (input: DataTableInput) => Promise<DataTableOutcome>
  /// Prefill for the Data Table range field (the multi-cell selection).
  readonly onGetDataTableRange: () => string
  /// Fill > Series… OK; returns an error message, or null on success.
  readonly onFillSeries: (options: FillSeriesOptions) => string | null
  /// Series dialog defaults (selection shape, workbook date system).
  readonly onGetFillSeriesContext: () => FillSeriesContext
}

export interface PageLayoutEcho {
  readonly orientation?: 'portrait' | 'landscape' | undefined
  readonly paperSize?: number | undefined
  readonly scale?: number | undefined
  readonly fitToWidth?: number | undefined
  readonly fitToHeight?: number | undefined
  readonly margins?: 'normal' | 'wide' | 'narrow' | undefined
  readonly printGridlines?: boolean | undefined
  readonly printHeadings?: boolean | undefined
  readonly showGridlines: boolean
  readonly showHeadings: boolean
  /// Mirrored grid (column A at the right edge) for the active sheet.
  readonly rightToLeft: boolean
  readonly printArea?: string | null | undefined
  readonly printTitles?: string | null | undefined
  readonly header?: HeaderFooterParts | null | undefined
  readonly footer?: HeaderFooterParts | null | undefined
  /// Page Break Preview overlay on for the active sheet (View tab echo).
  readonly pageBreakPreview?: boolean | undefined
}

interface PivotPaneState {
  readonly seed: PivotEditSeed
  readonly model: PivotLayoutModel
  readonly deferred: boolean
  readonly dirty: boolean
  readonly error: string | null
}

const PIVOT_MODEL_ERRORS: Record<PivotModelError, StringKey> = {
  needRow: 'appNeedRowField',
  needValue: 'dlgPivotErrNeedValue',
  colNeedsSingleValue: 'dlgPivotErrColNeedsSingleValue',
  calcIncomplete: 'dlgPivotErrCalcFieldIncomplete',
  rangeStep: 'dlgPivotErrRangeStep',
  labelFilterText: 'dlgPivotErrLabelFilterText',
  oneValueFilter: 'dlgPivotErrOneValueFilter',
  filterConflict: 'dlgPivotErrFilterConflict',
  dupValueName: 'dlgPivotErrDupValueName',
}

type ShellModal =
  | 'formatCells'
  | 'link'
  | 'sort'
  | 'dedupe'
  | 'createTable'
  | 'resizeTable'
  | 'nameManager'
  | 'pivot'
  | 'subtotal'
  | 'goalSeek'
  | 'dataTable'
  | 'fillSeries'
  | 'consolidate'
  | 'goTo'
  | 'queries'
  | 'zoom'
  | 'allowEditRanges'

const SHELL_MODAL_COMMANDS: Record<string, ShellModal> = {
  'format-cells': 'formatCells',
  'link-open': 'link',
  'sort-custom-open': 'sort',
  'remove-duplicates-open': 'dedupe',
  'table-create-open': 'createTable',
  'table-resize-open': 'resizeTable',
  'name-manager-open': 'nameManager',
  'pivot-open': 'pivot',
  'goal-seek-open': 'goalSeek',
  'data-table-open': 'dataTable',
  'fill-series-open': 'fillSeries',
  'subtotal-open': 'subtotal',
  'consolidate-open': 'consolidate',
  'goto-open': 'goTo',
  'queries-open': 'queries',
  'allow-edit-ranges-open': 'allowEditRanges',
}

export function ExcelShell({
  prompt,
  presenting,
  preview,
  aiProposal,
  selectionFormat,
  formatPainterActive,
  sheetHasContent,
  aiBusy,
  sessionUsage,
  aiSubscription,
  chat,
  historicChat,
  aiProject,
  renderSkillCard,
  skillNotes,
  onTemplateSkill,
  openAiRequest,
  attachments,
  attachNotice,
  onPickAttachments,
  onDrivePicked,
  docMention,
  onAddAttachmentPaths,
  onAddPastedImage,
  onRemoveAttachment,
  onGetSortColumns,
  onGetSheetProtection,
  onProtectSheet,
  onUnprotectSheet,
  sheetTabActions,
  onGetWorkbookProtection,
  passwordProtected,
  spellcheckOn,
  formulaBarVisible,
  crossHighlightVisible,
  onGetProtectedRanges,
  onApplyProtectedRanges,
  onGetDefinedNames,
  onDefinedNameAction,
  onGetPivotFields,
  onGetSourceRange,
  onCreatePivot,
  onGetPivotEditSeed,
  onEditPivot,
  onGetPivotFieldMembers,
  pivotSelectionKey,
  onRefreshPivot,
  onIsSelectionInPivot,
  onGetActiveCell,
  onGetAnchorValue,
  activeCellA1,
  onGoToReference,
  onListDefinedNames,
  onReadWorkbookQueries,
  onReadPasteSpecialSource,
  onPasteSpecial,
  functionArguments,
  onListFunctions,
  onCreateSubtotal,
  onCreateConsolidate,
  onGetConsolidateDefault,
  onApplyHeaderFooter,
  printHost,
  onClosePrint,
  onPromptChange,
  onSend,
  onStop,
  onNewChat,
  onUndo,
  aiScopeRange,
  aiScopeColumns,
  aiScopeLocked,
  onAiScopeDismiss,
  onAiCitation,
  onCommand,
  onIsCellEditing,
  openingWorkbook,
  statusMessage,
  emptyCsvNotice,
  odsNotice,
  onOpenWorkbook,
  onDismissEmptyCsvNotice,
  notices = [],
  onDismissNotice,
  zoomPercent,
  statusBarFuncs,
  onToggleStatusBarFunc,
  canSave,
  readOnly = false,
  onSave,
  canSaveAs,
  onSaveAs,
  onNameWithAi,
  onRedo,
  canUndo,
  canRedo,
  autoSave,
  onAutoSaveChange,
  selectedChart,
  selectedShape,
  selectedTable,
  outlineSummary,
  selectedVisualKind,
  tableCreatedSeq,
  onGetCreateTableRange,
  pageLayout,
  calcManual,
  queryConnections,
  showFormulas,
  onGoalSeek,
  onDataTable,
  onGetDataTableRange,
  onFillSeries,
  onGetFillSeriesContext,
}: ExcelShellProps): React.JSX.Element {
  const { t } = useI18n()
  // The .ods import line: the same value for the life of the document, so a
  // command's transient status message never hides or replaces it.
  const odsNoticeText = odsNotice ? odsConversionNoticeText(odsNotice, t) : null
  const [activeTab, setActiveTab] = useState<RibbonTab>('Home')
  const collapse = useRibbonCollapse('ai-sheets-ribbon-collapsed', {
    collapse: t('appRibbonCollapse'),
    expand: t('appRibbonExpand'),
    // ⌥⌘K / Ctrl+Alt+K: the icon-only middle density (docs parity, see #362)
    compact: t('appRibbonCompact'),
    expandFull: t('appRibbonExpand'),
  })
  // Persisted so a closed AI panel stays closed on next launch (docs/slides parity)
  const [isCopilotOpen, setIsCopilotOpen] = useState(
    () => !WEB_VIEW && aiPanelInitiallyOpen('ai-sheets-show-ai'),
  )
  // the sidebar switch is a soft hide; it closes the panel when it turns off
  const aiSidebarEnabled = useAiSidebarEnabled(setIsCopilotOpen)
  // Native listener, delegated because each ribbon tab mounts its own `.ribbon`,
  // and because React registers wheel as passive, which forbids preventDefault.
  useEffect(() => {
    window.addEventListener('wheel', scrollRibbonOnWheel, { passive: false })
    return () => window.removeEventListener('wheel', scrollRibbonOnWheel)
  }, [])
  useEffect(() => {
    if (!WEB_VIEW) rememberAiPanelOpen('ai-sheets-show-ai', isCopilotOpen)
  }, [isCopilotOpen])
  // Split panes (decision 0036): as the secondary pane the dock is forced to
  // the rail, and the rail's click asks the shell to focus this pane first.
  const aiDock = useAiDock(isCopilotOpen, setIsCopilotOpen)
  // the "show the AI sidebar" setting off hides the copilot rail (soft hide):
  // an explicit AI action (ribbon run, toggle) still opens the panel, and
  // closing it returns to hidden — no dead affordances, no invisible runs
  useEffect(() => {
    if (openAiRequest) setIsCopilotOpen(true)
  }, [openAiRequest])
  const [activeModal, setActiveModal] = useState<ShellModal | null>(null)
  const closeModal = (): void => setActiveModal(null)
  const [axisSizeTarget, setAxisSizeTarget] = useState<'row' | 'col' | null>(null)
  const [pivotPane, setPivotPane] = useState<PivotPaneState | null>(null)
  /// Pane the user closed for this pivot; reopens once the selection leaves it.
  const dismissedPivotRef = useRef<string | null>(null)
  const openPivotPane = (): void => {
    const seed = onGetPivotEditSeed()
    if (!seed) return
    dismissedPivotRef.current = null
    setPivotPane({ seed, model: seed.model, deferred: false, dirty: false, error: null })
  }
  const applyPivotModel = (pane: PivotPaneState, model: PivotLayoutModel): PivotPaneState => {
    const invalid = validatePivotModel(model)
    if (invalid !== null)
      return { ...pane, model, dirty: false, error: t(PIVOT_MODEL_ERRORS[invalid]) }
    const failure = onEditPivot(modelToConfig(model, pane.seed.sourceRange, pane.seed.targetCell))
    return { ...pane, model, dirty: false, error: failure }
  }
  useEffect(() => {
    if (pivotSelectionKey === null) {
      // Leaving the pivot hides the pane unless deferred edits would be lost,
      // and a dismissed pane may open again on the next visit.
      dismissedPivotRef.current = null
      setPivotPane((current) => (current && !(current.deferred && current.dirty) ? null : current))
      return
    }
    if (pivotPane?.seed.key === pivotSelectionKey) return
    // Another pivot: the pane always follows the cursor so edits never land
    // on the previous table; a missing seed leaves it closed.
    setPivotPane(null)
    if (dismissedPivotRef.current !== pivotSelectionKey) openPivotPane()
    // Only the pivot identity drives this; the callbacks are App-scoped closures.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pivotSelectionKey])
  /** null = closed; otherwise the catalog category to open on and the cell the formula lands in */
  const [insertFunction, setInsertFunction] = useState<{
    category: string
    target: FunctionTarget
  } | null>(null)
  const insertFunctionOpen = insertFunction !== null
  const liveFunctions = useMemo(
    () => (insertFunctionOpen ? onListFunctions() : []),
    [insertFunctionOpen],
  )
  const insertFunctionOpenRef = useRef(insertFunctionOpen)
  insertFunctionOpenRef.current = insertFunctionOpen
  const openInsertFunction = (category: string): void => {
    // The modeless Function Arguments card keeps its cell: a grid pick moved
    // the active cell, so a second fx click must not re-target the session.
    if (insertFunctionOpenRef.current) return
    void functionArguments.readTarget().then((target) => {
      if (target && !insertFunctionOpenRef.current) setInsertFunction({ category, target })
    })
  }
  const [pasteSpecialSource, setPasteSpecialSource] = useState<PasteSpecialSource | null>(null)
  const [statsMenuAt, setStatsMenuAt] = useState<{ x: number; y: number } | null>(null)
  // The quick-access row is a per-PC choice; another sheet tab changing it
  // reaches this one through the storage event.
  const [quickAccess, setQuickAccess] = useState(() => readQuickAccess(globalThis.localStorage))
  const [quickAccessMenuAt, setQuickAccessMenuAt] = useState<{ x: number; y: number } | null>(null)
  const changeQuickAccess = (next: string[]): void => {
    setQuickAccess(next)
    writeQuickAccess(globalThis.localStorage, next)
  }
  useEffect(() => {
    const onStorage = (event: StorageEvent): void => {
      if (event.key === QUICK_ACCESS_STORAGE_KEY) setQuickAccess(parseQuickAccess(event.newValue))
    }
    window.addEventListener('storage', onStorage)
    return () => window.removeEventListener('storage', onStorage)
  }, [])
  const openStatsMenu = (event: { clientX: number; clientY: number; preventDefault(): void }) => {
    event.preventDefault()
    setStatsMenuAt({ x: event.clientX, y: event.clientY })
  }
  useEffect(() => {
    // Univer owns the footer that hosts the sheet tabs and the statistics;
    // right-clicking anywhere in it outside the tab strip opens our menu.
    // Everything else the decision covers is sheet-context-menu.ts's: the
    // grid right-click must cancel the DOM event or Electron's native menu
    // stacks on top of Univer's own (genoffice#1816).
    const onContextMenu = (event: MouseEvent): void => {
      const action = sheetContextMenuAction(event.target)
      if (action.statsMenu) openStatsMenu(event)
      else if (action.suppressNativeMenu) event.preventDefault()
    }
    document.addEventListener('contextmenu', onContextMenu)
    return () => document.removeEventListener('contextmenu', onContextMenu)
  }, [])
  const [showHeaderFooter, setShowHeaderFooter] = useState(false)
  const [printRevision, setPrintRevision] = useState(0)
  const [protectSheetMode, setProtectSheetMode] = useState<'protect' | 'unprotect' | null>(null)
  /// Non-null while the Chart Design → Add Chart Element text prompt is open.
  const [chartTextTarget, setChartTextTarget] = useState<ChartTextTarget | null>(null)
  const onCommandRef = useRef(onCommand)
  const onIsCellEditingRef = useRef(onIsCellEditing)
  const openingWorkbookRef = useRef(openingWorkbook)
  onCommandRef.current = onCommand
  onIsCellEditingRef.current = onIsCellEditing
  openingWorkbookRef.current = openingWorkbook
  const dispatchCommand = (command: string): void => {
    if (!ribbonCommandAllowed(readOnly, command)) return
    const modal = SHELL_MODAL_COMMANDS[command]
    if (modal) setActiveModal(modal)
    else if (command === 'row-height-open') setAxisSizeTarget('row')
    else if (command === 'col-width-open') setAxisSizeTarget('col')
    else if (command === 'pivot-edit') openPivotPane()
    else if (command === 'insert-function-open') openInsertFunction('All')
    else if (command.startsWith('insert-function-open:'))
      openInsertFunction(command.slice('insert-function-open:'.length))
    else if (command === PASTE_SPECIAL_OPEN_SHELL_COMMAND) {
      void onReadPasteSpecialSource().then((source) => setPasteSpecialSource(source))
    } else if (command === 'header-footer-open') setShowHeaderFooter(true)
    else if (command === 'sheet-protect') {
      const protection = onGetSheetProtection()
      if (!protection) onCommand('sheet-protect')
      else if (!protection.protected) setProtectSheetMode('protect')
      else if (protection.hasPassword) setProtectSheetMode('unprotect')
      else onCommand('sheet-unprotect')
    } else if (command === 'ai-open-panel') setIsCopilotOpen(true)
    else if (command === 'ai-toggle-panel') setIsCopilotOpen((v) => !v)
    else if (command === 'chart-element-title') setChartTextTarget('title')
    else if (command === 'chart-element-axis-cat') setChartTextTarget('axis-category')
    else if (command === 'chart-element-axis-val') setChartTextTarget('axis-value')
    else if (command === 'formula-bar-toggle') toggleFormulaBarExpand()
    else onCommand(command)
  }
  const dispatchCommandRef = useRef(dispatchCommand)
  dispatchCommandRef.current = dispatchCommand
  const quickAccessRef = useRef(quickAccess)
  const runQuickAccessRef = useRef<(index: number) => void>(() => {})
  useEffect(() => {
    setContextMenuCommandSink((command) => dispatchCommandRef.current(command))
    const unregisterFx = registerFxButtonOpener(() =>
      dispatchCommandRef.current('insert-function-open'),
    )
    const unregisterPasteSpecial = registerPasteSpecialOpener(() =>
      dispatchCommandRef.current(PASTE_SPECIAL_OPEN_SHELL_COMMAND),
    )
    return () => {
      setContextMenuCommandSink(null)
      unregisterPasteSpecial()
      unregisterFx()
    }
  }, [])
  useEffect(() => {
    // Table + gating live in global-shortcuts.ts; text fields (AI chat,
    // dialogs, Univer's find/replace and formula bar) never trigger these.
    const onKeyDown = (event: KeyboardEvent): void => {
      if (openingWorkbookRef.current || event.isComposing) return
      const action = resolveGlobalShortcut(event, {
        isMac: IS_MAC,
        modalOpen: isModalOpen(),
        cellEditing: onIsCellEditingRef.current(),
        gridTarget: isGridKeyTarget(event.target),
        formulaBarTarget: isFormulaBarKeyTarget(event.target),
        currencySymbol: ribbonCurrencySymbol(getLang()),
        datePattern: ribbonDatePattern(getLang()),
      })
      if (!action) {
        // Alt+digit runs the Nth quick-access button; same gate as the
        // table's `sheet` rows, since most of these write to the range
        const slot = quickAccessSlotForKey(event, IS_MAC)
        if (slot === null || slot >= quickAccessRef.current.length) return
        if (isModalOpen() || onIsCellEditingRef.current() || !isGridKeyTarget(event.target)) return
        event.preventDefault()
        runQuickAccessRef.current(slot)
        return
      }
      event.preventDefault()
      if (action.kind === 'dialog') {
        setActiveModal(action.dialog === 'formatCells' ? 'formatCells' : 'goTo')
        return
      }
      dispatchCommandRef.current(action.command)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [])
  // Univer's shortcut dispatcher captures keydown and binds Backspace to
  // "delete-and-start-editing" (active cell only). Register on window
  // capture *here* (child effect runs before App creates Univer) so we
  // win the race and clear the whole selection instead. Keep the listener
  // mounted once: re-binding after Univer starts would lose capture order.
  useEffect(() => {
    const onKeyDownCapture = (event: KeyboardEvent): void => {
      if (openingWorkbookRef.current || event.defaultPrevented || event.isComposing) return
      const editing = onIsCellEditingRef.current()
      const modal = isModalOpen()
      const history = captureHistoryShortcut(event, editing, modal)
      if (history) {
        event.preventDefault()
        event.stopImmediatePropagation()
        dispatchCommandRef.current(history)
        return
      }
      if (modal || editing) return
      if ((event.ctrlKey || event.metaKey) && isGridKeyTarget(event.target))
        normalizeGridShortcut(event)
      if (!shouldInterceptClearSelection(event, editing)) return
      event.preventDefault()
      event.stopImmediatePropagation()
      onCommandRef.current('clear-contents')
    }
    window.addEventListener('keydown', onKeyDownCapture, true)
    return () => window.removeEventListener('keydown', onKeyDownCapture, true)
  }, [])
  // Deselecting while on the contextual tab lands back on Home.
  useEffect(() => {
    if (!selectedChart && activeTab === 'Chart Design') setActiveTab('Home')
  }, [selectedChart, activeTab])
  // Leaving a table while on its tab lands back on Home.
  useEffect(() => {
    if (!selectedTable && activeTab === 'Table Design') setActiveTab('Home')
  }, [selectedTable, activeTab])
  useEffect(() => {
    if (
      (activeTab === 'Shape Format' && selectedVisualKind !== 'shape') ||
      (activeTab === 'Picture Format' && selectedVisualKind !== 'image')
    ) {
      setActiveTab('Home')
    }
  }, [selectedVisualKind, activeTab])
  // A freshly created table activates its tab (Excel). The create may finish
  // asynchronously (streamed rows load first), so the signal is a counter,
  // consumed only once the selection echo has caught up with the new table.
  const seenTableCreatedSeq = useRef(tableCreatedSeq)
  useEffect(() => {
    if (tableCreatedSeq === seenTableCreatedSeq.current || !selectedTable) return
    seenTableCreatedSeq.current = tableCreatedSeq
    setActiveTab('Table Design')
  }, [tableCreatedSeq, selectedTable])
  // Univer's formula-bar Name Box (the defined-name selector) is the only
  // cell-reference box; the Go To ▾ arrow rides inside the bar next to it.
  // The bar is Univer-owned DOM that can remount with the workbench, so the
  // button is (re)inserted on mutation rather than rendered by React.
  const gotoTip = t('appGoToButtonTitle')
  const gotoTipRef = useRef(gotoTip)
  gotoTipRef.current = gotoTip
  useEffect(() => {
    const button = document.querySelector<HTMLButtonElement>('.goto-in-bar')
    if (button) button.dataset['tip'] = gotoTip
  }, [gotoTip])
  useEffect(() => {
    const ensure = (): void => {
      // The Name Box sits in a fixed-width block wrapper; the flex row is the
      // bar itself, so the button must ride as the wrapper's sibling.
      const wrapper = document.querySelector('[data-u-comp="defined-name"]')?.parentElement
      const bar = wrapper?.parentElement
      if (!wrapper || !bar) return
      let button = bar.querySelector<HTMLButtonElement>('.goto-in-bar')
      if (!button) {
        button = document.createElement('button')
        button.type = 'button'
        button.className = 'goto-in-bar'
        button.textContent = '▾'
        button.setAttribute('aria-label', 'Go To')
        button.addEventListener('click', () => setActiveModal('goTo'))
        wrapper.after(button)
      }
      if (button.dataset['tip'] !== gotoTipRef.current) button.dataset['tip'] = gotoTipRef.current
      // a viewer reads the selected cell's address there and types no reference or new name
      const nameBox = WEB_VIEW ? wrapper.querySelector('input') : null
      if (nameBox && !nameBox.readOnly) {
        nameBox.readOnly = true
        nameBox.tabIndex = -1
      }
    }
    ensure()
    const container = document.getElementById('univer-container')
    if (!container) return undefined
    const observer = new MutationObserver(ensure)
    observer.observe(container, { childList: true, subtree: true })
    return () => {
      observer.disconnect()
      document.querySelector('.goto-in-bar')?.remove()
    }
  }, [])
  const visibleTabs: readonly RibbonTab[] = [
    ...ribbonTabs,
    ...(selectedChart ? (['Chart Design'] as const) : []),
    ...(selectedTable ? (['Table Design'] as const) : []),
    ...(selectedVisualKind === 'shape' ? (['Shape Format'] as const) : []),
    ...(selectedVisualKind === 'image' ? (['Picture Format'] as const) : []),
  ]
  const saveAsTitle = `${t('appSaveAs')} (${platformShortcuts('⇧⌘S')})`
  const quickAccessBuiltins: Record<
    QuickAccessBuiltin,
    { title: string; icon: React.JSX.Element; disabled: boolean; run: () => void }
  > = {
    save: { title: t('appSaveTitle'), icon: <SaveIcon />, disabled: !canSave, run: onSave },
    'save-as': { title: saveAsTitle, icon: <SaveAsIcon />, disabled: !canSaveAs, run: onSaveAs },
    'name-with-ai': {
      title: t('aiNameFile'),
      icon: <AiMark />,
      disabled: !canSaveAs,
      run: onNameWithAi,
    },
    undo: { title: t('undo'), icon: <UndoIcon />, disabled: !canUndo, run: () => onUndo() },
    redo: { title: t('redo'), icon: <RedoIcon />, disabled: !canRedo, run: onRedo },
  }
  const runQuickAccess = (index: number): void => {
    const item = quickAccessItem(quickAccess[index] ?? '')
    if (!item) return
    if (item.builtin) {
      const builtin = quickAccessBuiltins[item.builtin]
      if (!builtin.disabled) builtin.run()
    } else if (item.command) dispatchCommand(item.command)
  }
  quickAccessRef.current = quickAccess
  runQuickAccessRef.current = runQuickAccess

  return (
    <main
      className={`app-shell ${aiDock.open ? '' : 'copilot-collapsed'}${presenting ? ' sheet-presenting' : ''}${WEB_VIEW ? ' web-view' : ''}`}
      inert={openingWorkbook}
      aria-busy={openingWorkbook}
    >
      {!WEB_VIEW && (
        <header className={`excel-header ${collapse.rootClass}`} ref={collapse.rootRef}>
          <nav
            // a row longer than the default gives the tabs their room back in a
            // narrow window (styles.css)
            className={`ribbon-tabs ${IN_TAB ? '' : IS_MAC ? 'ribbon-tabs-mac' : 'ribbon-tabs-win'}${quickAccess.length > DEFAULT_QUICK_ACCESS.length ? ' qa-crowded' : ''}`}
            aria-label={t('dlgNmWorkbook')}
            onDoubleClick={collapse.onTabsDoubleClick}
          >
            {quickAccess.map((id, index) => {
              const item = quickAccessItem(id)
              if (!item) return null
              const builtin = item.builtin ? quickAccessBuiltins[item.builtin] : null
              const digit = IS_MAC ? null : quickAccessDigit(index)
              const title = `${builtin ? builtin.title : t(item.labelKey)}${digit ? ` (Alt+${digit})` : ''}`
              return (
                <button
                  type="button"
                  className="qa-btn"
                  key={id}
                  data-tip={title}
                  aria-label={title}
                  disabled={builtin?.disabled ?? false}
                  onClick={() => runQuickAccess(index)}
                >
                  {builtin ? builtin.icon : <ToolSymbol symbol={item.symbol ?? ''} />}
                </button>
              )
            })}
            <button
              type="button"
              className="qa-btn qa-customize"
              data-tip={t('appQuickAccessCustomize')}
              aria-label={t('appQuickAccessCustomize')}
              aria-haspopup="menu"
              aria-expanded={quickAccessMenuAt !== null}
              onClick={(event) => {
                const box = event.currentTarget.getBoundingClientRect()
                setQuickAccessMenuAt((at) => (at ? null : { x: box.left, y: box.bottom + 2 }))
              }}
            >
              <CaretIcon />
            </button>
            {autoSaveOffered() && (
              <label
                className={`autosave-toggle ${autoSave ? 'on' : ''}`}
                data-tip={t('appAutoSaveTip')}
              >
                <span className="autosave-knob" />
                <span className="autosave-text">{t('appAutoSave')}</span>
                <input
                  type="checkbox"
                  checked={autoSave}
                  onChange={(e) => onAutoSaveChange(e.target.checked)}
                />
              </label>
            )}
            <span className="qa-sep" aria-hidden="true" />
            <RibbonTabStrip active={activeTab}>
              {visibleTabs.map((tab) => (
                <button
                  className={`${collapse.tabClass(tab === activeTab)} ${CONTEXTUAL_TABS.includes(tab) ? 'contextual' : ''}`}
                  data-tip={collapse.tabTip(tab === activeTab)}
                  key={tab}
                  onClick={() => {
                    collapse.onTabPress(tab === activeTab)
                    setActiveTab(tab)
                  }}
                >
                  {t(TAB_LABEL[tab])}
                </button>
              ))}
            </RibbonTabStrip>
            <span className="ribbon-tabs-spacer" />
            <span className="workbook-status" role="status" aria-live="polite">
              {statusMessage}
            </span>
          </nav>

          <Ribbon
            activeTab={activeTab}
            selectionFormat={selectionFormat}
            formatPainterActive={formatPainterActive}
            sheetHasContent={sheetHasContent}
            sheetProtected={onGetSheetProtection()?.protected ?? null}
            workbookProtected={onGetWorkbookProtection()}
            passwordProtected={passwordProtected}
            spellcheckOn={spellcheckOn}
            formulaBarVisible={formulaBarVisible}
            crossHighlightVisible={crossHighlightVisible}
            pageLayout={pageLayout}
            selectedChart={selectedChart}
            selectedShape={selectedShape}
            selectedTable={selectedTable}
            outlineSummary={outlineSummary}
            onListNames={() => {
              // Names scoped to another sheet resolve to #NAME? here; only
              // workbook-scoped and active-sheet names are usable in a formula.
              const data = onGetDefinedNames()
              return data.names
                .filter(
                  (entry) =>
                    entry.scopeSheetId === null || entry.scopeSheetId === data.activeSheetId,
                )
                .map((entry) => entry.name)
            }}
            calcManual={calcManual}
            queryConnections={queryConnections}
            showFormulas={showFormulas}
            onRefreshPivot={onRefreshPivot}
            onIsSelectionInPivot={onIsSelectionInPivot}
            onCommand={dispatchCommand}
            onAiRun={(nextPrompt) => {
              setIsCopilotOpen(true)
              onSend(nextPrompt)
            }}
            aiOpen={aiDock.open}
            onAiToggle={() => setIsCopilotOpen((open) => !open)}
          />
          <RibbonScrollCues host={collapse.rootRef} />
        </header>
      )}

      {/* AI panel docks on the left, full height under the ribbon (unified with docs) */}
      <div
        className={`sheet-body${(!aiSidebarEnabled && !aiDock.open) || WEB_AI_OFF ? ' ai-dock-off' : ''}`}
      >
        {!WEB_AI_OFF && (
          <Suspense fallback={null}>
            <AiChatPanel
              isOpen={aiDock.open}
              focusRequest={openAiRequest}
              hideRail={!aiSidebarEnabled}
              hasContent={sheetHasContent}
              chat={chat}
              {...(historicChat !== undefined ? { historicChat } : {})}
              renderSkillCard={renderSkillCard}
              skillNotes={skillNotes}
              onTemplateSkill={onTemplateSkill}
              attachments={attachments}
              attachNotice={attachNotice}
              onPickAttachments={onPickAttachments}
              onDrivePicked={onDrivePicked}
              docMention={docMention}
              onAddAttachmentPaths={onAddAttachmentPaths}
              onAddPastedImage={onAddPastedImage}
              onRemoveAttachment={onRemoveAttachment}
              prompt={prompt}
              preview={preview}
              proposalPanel={aiProposal}
              aiBusy={aiBusy}
              sessionUsage={sessionUsage}
              subscription={aiSubscription}
              onPromptChange={onPromptChange}
              onSend={onSend}
              onSendQueued={(text, atts, skillUse) => {
                // the panel asks the send gate first: a message stays queued while it asks to
                // connect or shows the first-use notice
                if (aiBusy || aiProposal.proposal.kind === 'pending') return false
                onSend(text, atts, undefined, skillUse)
                return true
              }}
              onStop={onStop}
              onNewChat={onNewChat}
              onUndo={onUndo}
              scopeRange={aiScopeRange}
              scopeColumns={aiScopeColumns}
              scopeLocked={aiScopeLocked}
              onScopeDismiss={onAiScopeDismiss}
              onCitation={onAiCitation}
              onExpand={aiDock.onExpand}
              onCollapse={() => setIsCopilotOpen(false)}
              project={aiProject}
            />
          </Suspense>
        )}
        <div className="sheet-main">
          <section className="workbook-area">
            <div id="univer-container" className="spreadsheet" />
            {emptyCsvNotice && (
              <div className="csv-empty-notice" role="status">
                <span>{t('appCsvEmpty')}</span>
                <button type="button" onClick={onOpenWorkbook}>
                  {t('appOpenWorkbookTitle')}
                </button>
                <button
                  type="button"
                  className="csv-empty-notice-close"
                  aria-label={t('close')}
                  onClick={onDismissEmptyCsvNotice}
                >
                  ×
                </button>
              </div>
            )}
            {notices.length > 0 && (
              <div className="sheet-notices">
                {notices.map((notice, index) => (
                  <div
                    key={index}
                    className={`csv-empty-notice${notice.tone === 'error' ? ' error' : ''}`}
                    role={notice.tone === 'error' ? 'alert' : 'status'}
                  >
                    <span>{notice.text}</span>
                    {notice.copy !== undefined && (
                      <CopyButton key={notice.copy} text={notice.copy} />
                    )}
                    <button
                      type="button"
                      className="csv-empty-notice-close"
                      aria-label={t('close')}
                      onClick={() => onDismissNotice?.(notice)}
                    >
                      ×
                    </button>
                  </div>
                ))}
              </div>
            )}
          </section>
          {/* Status bar spans the sheet column only — the AI dock keeps the full window height (unified with docs/slides). */}
          <footer className="status-bar" onContextMenu={openStatsMenu}>
            <div className="status-left">
              {/* Formula view is per sheet and survives a save, so a sheet can
                  open showing formulas instead of values. Say so in the status
                  bar: the one-off toast that announced the switch is gone by
                  the time anyone notices, and the sheet looks broken. */}
              {showFormulas && (
                <span className="status-flag" role="status" title={t('appShowingFormulas')}>
                  {t('appShowingFormulasActive')}
                </span>
              )}
              {/* The document was opened from an .ods copy: saving writes an
                  .xlsx. A document fact, so it stays beside the shared status
                  chip, in its own value that command messages never clear. */}
              {odsNoticeText && (
                <span className="status-flag status-ods" role="status" title={odsNoticeText}>
                  {odsNoticeText}
                </span>
              )}
              <span className="status-msg">{statusMessage}</span>
            </div>
            <div className="status-right">
              {/* One-of-N view switcher, so it is a radiogroup rather than a
                  second set of buttons named like the View tab's. */}
              <div
                className="view-switch"
                role="radiogroup"
                aria-label={t('appGroupWorkbookViews')}
              >
                <button
                  className="view-btn"
                  role="radio"
                  data-tip={t('appNormalViewTip')}
                  aria-label={t('appNormalViewTip')}
                  aria-checked={pageLayout.pageBreakPreview !== true}
                  onClick={() => {
                    if (pageLayout.pageBreakPreview === true) onCommand('toggle-page-break-preview')
                  }}
                >
                  ▦
                </button>
                <button
                  className="view-btn"
                  role="radio"
                  data-tip={t('appPageBreakPreviewTip')}
                  aria-label={t('appPageBreakPreviewTip')}
                  aria-checked={pageLayout.pageBreakPreview === true}
                  onClick={() => {
                    if (pageLayout.pageBreakPreview !== true) onCommand('toggle-page-break-preview')
                  }}
                >
                  ┆
                </button>
              </div>
              <button
                className="zoom-btn"
                data-tip={t('zoomOut')}
                aria-label={t('zoomOut')}
                onClick={() => onCommand('zoom-out')}
              >
                −
              </button>
              <input
                className="zoom-slider"
                type="range"
                min={SHEET_ZOOM_MIN}
                max={SHEET_ZOOM_MAX}
                value={clampZoomPercent(zoomPercent)}
                onChange={(event) => onCommand(`zoom:${event.target.value}`)}
              />
              <button
                className="zoom-btn"
                data-tip={t('zoomIn')}
                aria-label={t('zoomIn')}
                onClick={() => onCommand('zoom-in')}
              >
                +
              </button>
              <button
                className="zoom-value"
                data-tip={t('appZoomLevel')}
                aria-label={t('appZoomLevel')}
                onClick={() => setActiveModal('zoom')}
              >
                {zoomPercent}%
              </button>
            </div>
          </footer>
          {quickAccessMenuAt && (
            <QuickAccessMenu
              at={quickAccessMenuAt}
              ids={quickAccess}
              showDigits={!IS_MAC}
              builtinTitle={(builtin) => quickAccessBuiltins[builtin].title}
              onChange={changeQuickAccess}
              onClose={() => setQuickAccessMenuAt(null)}
            />
          )}
          {statsMenuAt && (
            <StatusBarStatsMenu
              at={statsMenuAt}
              enabled={statusBarFuncs}
              onToggle={onToggleStatusBarFunc}
              onClose={() => setStatsMenuAt(null)}
            />
          )}
        </div>
      </div>
      <Suspense fallback={null}>
        {activeModal === 'formatCells' && (
          <FormatCellsDialog
            selectionFormat={selectionFormat}
            anchorValue={onGetAnchorValue()}
            onCommand={onCommand}
            onClose={closeModal}
          />
        )}
        {axisSizeTarget && (
          <AxisSizeDialog
            axis={axisSizeTarget}
            onCommand={onCommand}
            onClose={() => setAxisSizeTarget(null)}
          />
        )}
        {activeModal === 'link' && (
          <LinkDialog
            currentTarget={selectionFormat?.link ?? null}
            onCommand={onCommand}
            onClose={closeModal}
          />
        )}
        {chartTextTarget && selectedChart && (
          <ChartTextDialog
            target={chartTextTarget}
            initial={
              chartTextTarget === 'title'
                ? selectedChart.title
                : ((chartTextTarget === 'axis-category'
                    ? selectedChart.axisTitles?.category
                    : selectedChart.axisTitles?.value) ?? '')
            }
            onCommand={onCommand}
            onClose={() => setChartTextTarget(null)}
          />
        )}
        {activeModal === 'sort' && (
          <SortDialog columns={onGetSortColumns()} onCommand={onCommand} onClose={closeModal} />
        )}
        {activeModal === 'dedupe' && (
          <RemoveDuplicatesDialog onCommand={onCommand} onClose={closeModal} />
        )}
        {activeModal === 'createTable' && (
          <TableRangeDialog
            title={t('appCreateTable')}
            note={t('appCreateTableWhere')}
            initialRange={onGetCreateTableRange()}
            headersOption
            onSubmit={(range, headers) =>
              dispatchCommand(`table-create:${range}:${headers ? 1 : 0}`)
            }
            onClose={closeModal}
          />
        )}
        {activeModal === 'resizeTable' && selectedTable && (
          <TableRangeDialog
            title={t('appResizeTable')}
            note={t('appResizeTableNote')}
            initialRange={selectedTable.rangeA1}
            onSubmit={(range) => onCommand(`table-resize:${range}`)}
            onClose={closeModal}
          />
        )}
        {activeModal === 'nameManager' &&
          (() => {
            const data = onGetDefinedNames()
            return (
              <NameManagerDialog
                names={data.names}
                sheets={data.sheets}
                onAction={onDefinedNameAction}
                onClose={closeModal}
              />
            )
          })()}
        {activeModal === 'pivot' &&
          (() => {
            const sourceRange = onGetSourceRange()
            return (
              <PivotDialog
                hasFields={onGetPivotFields(sourceRange).length > 0}
                sourceRange={sourceRange}
                onCreate={(request) => {
                  const failure = onCreatePivot(request)
                  if (failure === null) openPivotPane()
                  return failure
                }}
                onClose={closeModal}
              />
            )
          })()}
        {pivotPane && (
          <PivotFieldPane
            fields={pivotPane.seed.fields}
            model={pivotPane.model}
            deferred={pivotPane.deferred}
            dirty={pivotPane.dirty}
            error={pivotPane.error}
            onModelChange={(model) =>
              setPivotPane(
                pivotPane.deferred
                  ? { ...pivotPane, model, dirty: true, error: null }
                  : applyPivotModel(pivotPane, model),
              )
            }
            onDeferredChange={(deferred) =>
              setPivotPane(
                !deferred && pivotPane.dirty
                  ? { ...applyPivotModel(pivotPane, pivotPane.model), deferred }
                  : { ...pivotPane, deferred },
              )
            }
            onUpdate={() => setPivotPane(applyPivotModel(pivotPane, pivotPane.model))}
            onGetFieldMembers={onGetPivotFieldMembers}
            onClose={() => {
              dismissedPivotRef.current = pivotPane.seed.key
              setPivotPane(null)
            }}
          />
        )}
        {activeModal === 'fillSeries' && (
          <FillSeriesDialog
            context={onGetFillSeriesContext()}
            defaultType={fillSeriesDefaultType(selectionFormat?.numberFormat)}
            onApply={onFillSeries}
            onClose={closeModal}
          />
        )}
        {activeModal === 'goalSeek' && (
          <GoalSeekDialog
            initialSetCell={onGetActiveCell()}
            onSolve={onGoalSeek}
            onClose={closeModal}
          />
        )}
        {activeModal === 'dataTable' && (
          <DataTableDialog
            initialRange={onGetDataTableRange()}
            onApply={onDataTable}
            onClose={closeModal}
          />
        )}
        {insertFunction !== null && (
          <InsertFunctionFlow
            functions={liveFunctions}
            target={insertFunction.target}
            initialCategory={insertFunction.category}
            host={functionArguments}
            onClose={() => setInsertFunction(null)}
          />
        )}
        {activeModal === 'subtotal' && (
          <SubtotalDialog
            fields={onGetPivotFields()}
            onCreate={onCreateSubtotal}
            onClose={closeModal}
          />
        )}
        {activeModal === 'consolidate' && (
          <ConsolidateDialog
            defaultReference={onGetConsolidateDefault()}
            targetLabel={onGetActiveCell()}
            onCreate={onCreateConsolidate}
            onClose={closeModal}
          />
        )}
        {activeModal === 'zoom' && (
          <ZoomDialog zoomPercent={zoomPercent} onCommand={onCommand} onClose={closeModal} />
        )}
        {pasteSpecialSource && (
          <PasteSpecialDialog
            source={pasteSpecialSource}
            onApply={(options) => onPasteSpecial(pasteSpecialSource, options)}
            onClose={() => setPasteSpecialSource(null)}
          />
        )}
        {activeModal === 'queries' && (
          <QueriesDialog load={onReadWorkbookQueries} onGo={onGoToReference} onClose={closeModal} />
        )}
        {activeModal === 'goTo' && (
          <GoToDialog names={onListDefinedNames()} onGo={onGoToReference} onClose={closeModal} />
        )}
        {protectSheetMode && (
          <ProtectSheetDialog
            mode={protectSheetMode}
            onProtect={onProtectSheet}
            onUnprotect={onUnprotectSheet}
            onClose={() => setProtectSheetMode(null)}
          />
        )}
        {activeModal === 'allowEditRanges' &&
          (() => {
            const snapshot = onGetProtectedRanges()
            return (
              <AllowEditRangesDialog
                ranges={
                  snapshot.error === null
                    ? snapshot.ranges.map((range) => ({
                        name: range.name,
                        sqref: range.sqref,
                        hasPassword: range.hasPassword,
                        locked: range.hasPassword && range.password === undefined,
                      }))
                    : []
                }
                defaultRef={activeCellA1}
                onApply={(ranges) => {
                  const failed = snapshot.error ?? onApplyProtectedRanges(ranges)
                  return failed instanceof Promise ? failed : Promise.resolve(failed)
                }}
                onClose={closeModal}
              />
            )
          })()}
        {printHost && (
          <PrintDialog
            host={printHost}
            onClose={onClosePrint}
            onPageSetup={() => setShowHeaderFooter(true)}
            revision={printRevision}
          />
        )}
        {showHeaderFooter && (
          <HeaderFooterDialog
            initialHeader={pageLayout.header ?? null}
            initialFooter={pageLayout.footer ?? null}
            onApply={onApplyHeaderFooter}
            onClose={() => {
              setShowHeaderFooter(false)
              setPrintRevision((value) => value + 1)
            }}
          />
        )}
      </Suspense>
      {!WEB_VIEW && (
        <SheetTabContextMenu
          actions={sheetTabActions}
          getSheetProtected={() => onGetSheetProtection()?.protected ?? null}
          getWorkbookLocked={onGetWorkbookProtection}
          onProtectSheet={() => dispatchCommand('sheet-protect')}
        />
      )}
    </main>
  )
}

const NO_SORT_LEVEL = -1

function SortDialog({
  columns,
  onCommand,
  onClose,
}: {
  readonly columns: { label: string; colIndex: number }[]
  readonly onCommand: (command: string) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [hasHeader, setHasHeader] = useState(true)
  const first = columns[0]?.colIndex ?? NO_SORT_LEVEL
  const [levels, setLevels] = useState<{ colIndex: number; order: 'a' | 'd' }[]>([
    { colIndex: first, order: 'a' },
    { colIndex: NO_SORT_LEVEL, order: 'a' },
    { colIndex: NO_SORT_LEVEL, order: 'a' },
  ])
  const apply = (): void => {
    const rules = levels
      .filter((level) => level.colIndex !== NO_SORT_LEVEL)
      .map((level) => `${level.colIndex}${level.order}`)
    if (rules.length > 0) onCommand(`sort-custom:${hasHeader ? 1 : 0}:${rules.join(',')}`)
    onClose()
  }
  const setLevel = (
    index: number,
    patch: Partial<{ colIndex: number; order: 'a' | 'd' }>,
  ): void => {
    setLevels((previous) =>
      previous.map((level, at) => (at === index ? { ...level, ...patch } : level)),
    )
  }
  return (
    <DialogFrame
      title={t('appCustomSort')}
      className="format-cells-dialog sort-dialog"
      header={<header>{t('appSort')}</header>}
      onClose={onClose}
      onConfirm={apply}
      confirmDisabled={levels.every((level) => level.colIndex === NO_SORT_LEVEL)}
    >
      <label className="sort-header-check">
        <input
          type="checkbox"
          checked={hasHeader}
          onChange={(event) => setHasHeader(event.target.checked)}
        />
        {t('appMyDataHasHeaders')}
      </label>
      {levels.map((level, index) => (
        <div className="sort-level" key={index}>
          <span>{t(index === 0 ? 'appSortBy' : 'appThenBy')}</span>
          <Dropdown
            ariaLabel={t(index === 0 ? 'appSortBy' : 'appThenBy')}
            value={String(level.colIndex)}
            options={[
              ...(index > 0 ? [{ value: String(NO_SORT_LEVEL), label: t('appSortNone') }] : []),
              ...columns.map((column) => ({
                value: String(column.colIndex),
                label: column.label,
              })),
            ]}
            onPick={(v) => setLevel(index, { colIndex: Number(v) })}
          />
          <Dropdown
            value={level.order}
            options={[
              { value: 'a', label: t('appSortAsc') },
              { value: 'd', label: t('appSortDesc') },
            ]}
            onPick={(v) => setLevel(index, { order: v })}
          />
        </div>
      ))}
    </DialogFrame>
  )
}

function RemoveDuplicatesDialog({
  onCommand,
  onClose,
}: {
  readonly onCommand: (command: string) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [hasHeader, setHasHeader] = useState(true)
  return (
    <DialogFrame
      title={t('appRemoveDuplicates')}
      className="format-cells-dialog sort-dialog"
      onClose={onClose}
      onConfirm={() => {
        onCommand(`remove-duplicates:${hasHeader ? 1 : 0}`)
        onClose()
      }}
    >
      <p className="dialog-note">{t('appRemoveDuplicatesNote')}</p>
      <label className="sort-header-check">
        <input
          type="checkbox"
          checked={hasHeader}
          onChange={(event) => setHasHeader(event.target.checked)}
        />
        {t('appMyDataHasHeaders')}
      </label>
    </DialogFrame>
  )
}

/// Table Name box: commits on Enter / blur, Esc restores.
function TableNameInput({
  name,
  onCommit,
}: {
  readonly name: string
  readonly onCommit: (name: string) => void
}): React.JSX.Element {
  const [value, setValue] = useState(name)
  // Escape blurs the box; the blur must then restore, not commit the stale text.
  const cancelledRef = useRef(false)
  const commit = (): void => {
    if (cancelledRef.current) {
      cancelledRef.current = false
      setValue(name)
      return
    }
    const next = value.trim()
    if (next.length > 0 && next !== name) onCommit(next)
    else setValue(name)
  }
  return (
    <input
      className="table-name-input"
      value={value}
      spellCheck={false}
      onChange={(event) => setValue(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === 'Enter') {
          event.preventDefault()
          commit()
          event.currentTarget.blur()
        } else if (event.key === 'Escape') {
          cancelledRef.current = true
          setValue(name)
          event.currentTarget.blur()
        }
        event.stopPropagation()
      }}
    />
  )
}

/// Excel's Table Styles gallery: Light / Medium / Dark rows of swatches
/// drawn from the same palette rules the grid renders with.
function TableStyleGallery({
  current,
  onPick,
}: {
  readonly current: string | null
  readonly onPick: (style: string) => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const wrapRef = useRef<HTMLDivElement>(null)
  useDismissablePopover(open, () => setOpen(false), { inside: () => [wrapRef.current] })
  useEscapeClose(open, () => setOpen(false))
  const families: { family: TableStyleFamily; label: string }[] = [
    { family: 'Light', label: t('appTableStyleFamilyLight') },
    { family: 'Medium', label: t('appTableStyleFamilyMedium') },
    { family: 'Dark', label: t('appTableStyleFamilyDark') },
  ]
  const swatch = (style: string, label: string): React.JSX.Element => {
    const palette = builtinTablePalette(style, undefined)
    const rowFill = (index: number): string | undefined =>
      index % 2 === 0 ? palette.stripeFill : (palette.secondRowStripeFill ?? palette.wholeTableFill)
    return (
      <button
        key={style}
        className={`table-style-swatch ${current === style ? 'active' : ''}`}
        data-tip={label}
        onClick={() => {
          onPick(style)
          setOpen(false)
        }}
      >
        <span
          className="swatch-row header"
          style={{
            background: palette.headerFill,
            borderColor: palette.borderColor ?? palette.wholeTableBorderColor ?? palette.headerFill,
          }}
        >
          {[0, 1, 2].map((cell) => (
            <i key={cell} style={{ background: palette.headerFontColor }} />
          ))}
        </span>
        {[0, 1, 2, 3].map((row) => (
          <span
            key={row}
            className="swatch-row"
            style={{ background: rowFill(row), borderColor: palette.innerHorizontalBorderColor }}
          >
            {[0, 1, 2].map((cell) => (
              <i key={cell} style={{ background: palette.bodyFontColor }} />
            ))}
          </span>
        ))}
      </button>
    )
  }
  const currentLabel = (() => {
    const match = current ? /^TableStyle(Light|Medium|Dark)(\d+)$/.exec(current) : null
    if (!match) return t('appGroupTableStyles')
    const family = families.find((entry) => entry.family === match[1])
    return `${family?.label ?? match[1]} ${match[2]}`
  })()
  return (
    <div className="table-style-gallery" ref={wrapRef}>
      <button
        className="styles-row as-button"
        data-tip={t('appTableStylesGalleryTip')}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        <ToolSymbol symbol="▦" />
        {currentLabel}
        <CaretIcon />
      </button>
      {open && (
        <div className="table-style-panel" role="dialog" aria-label={t('appGroupTableStyles')}>
          {families.map(({ family, label }) => (
            <section key={family}>
              <header>{label}</header>
              <div className="table-style-grid">
                {tableStyleNames(family).map((style, index) =>
                  swatch(style, `${label} ${index + 1}`),
                )}
              </div>
            </section>
          ))}
        </div>
      )}
    </div>
  )
}

/// Create Table (Ctrl+T) / Resize Table: one range box, optionally the
/// "My table has headers" check.
function TableRangeDialog({
  title,
  note,
  initialRange,
  headersOption = false,
  onSubmit,
  onClose,
}: {
  readonly title: string
  readonly note: string
  readonly initialRange: string
  readonly headersOption?: boolean
  readonly onSubmit: (range: string, headers: boolean) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [range, setRange] = useState(initialRange)
  const [headers, setHeaders] = useState(true)
  const submit = (): void => {
    if (range.trim().length === 0) return
    onSubmit(range.trim().toUpperCase(), headers)
    onClose()
  }
  return (
    <DialogFrame
      title={title}
      className="format-cells-dialog sort-dialog"
      onClose={onClose}
      onConfirm={submit}
    >
      <p className="dialog-note">{note}</p>
      <input
        className="table-range-input"
        autoFocus
        value={range}
        spellCheck={false}
        onChange={(event) => setRange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter') submit()
        }}
      />
      {headersOption && (
        <label className="sort-header-check">
          <input
            type="checkbox"
            checked={headers}
            onChange={(event) => setHeaders(event.target.checked)}
          />
          {t('appMyTableHasHeaders')}
        </label>
      )}
    </DialogFrame>
  )
}

/// Chart Design → Add Chart Element text prompt (title / axis titles).
/// An empty axis title removes that axis title; an empty chart title blanks it.
function ChartTextDialog({
  target,
  initial,
  onCommand,
  onClose,
}: {
  readonly target: ChartTextTarget
  readonly initial: string
  readonly onCommand: (command: string) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [value, setValue] = useState(initial)
  const { heading, command } = CHART_TEXT_LABELS[target]
  const apply = (): void => {
    onCommand(`${command}:${value.trim()}`)
    onClose()
  }
  return (
    <DialogFrame
      title={t(heading)}
      className="format-cells-dialog link-dialog"
      onClose={onClose}
      onConfirm={apply}
    >
      <label>
        {t(target === 'title' ? 'appTitleText' : 'appAxisTitleText')}
        <input
          autoFocus
          type="text"
          value={value}
          maxLength={255}
          onChange={(event) => setValue(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter') apply()
          }}
        />
      </label>
    </DialogFrame>
  )
}

/// Numeric row-height / column-width entry (Excel's Format → Row Height /
/// Column Width). Applies to the rows/columns of the current selection.
function AxisSizeDialog({
  axis,
  onCommand,
  onClose,
}: {
  readonly axis: 'row' | 'col'
  readonly onCommand: (command: string) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [value, setValue] = useState('')
  const max = axis === 'row' ? 409.5 : 255
  const parsed = Number(value.trim().replace(',', '.'))
  const valid = value.trim() !== '' && Number.isFinite(parsed) && parsed >= 0 && parsed <= max
  const apply = (): void => {
    if (!valid) return
    onCommand(`${axis === 'row' ? 'row-height' : 'col-width'}:${parsed}`)
    onClose()
  }
  return (
    <DialogFrame
      title={t(axis === 'row' ? 'appRowHeight' : 'appColWidth')}
      className="format-cells-dialog link-dialog"
      onClose={onClose}
      onConfirm={apply}
      confirmDisabled={!valid}
    >
      <label>
        {t(axis === 'row' ? 'appRowHeightLabel' : 'appColWidthLabel')}
        <input
          autoFocus
          type="text"
          inputMode="decimal"
          value={value}
          onChange={(event) => setValue(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter') apply()
          }}
        />
      </label>
    </DialogFrame>
  )
}

function LinkDialog({
  currentTarget,
  onCommand,
  onClose,
}: {
  readonly currentTarget: string | null
  readonly onCommand: (command: string) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [value, setValue] = useState(currentTarget ?? '')
  const apply = (): void => {
    if (value.trim()) onCommand(`link-set:${encodeURIComponent(value)}`)
    onClose()
  }
  return (
    <DialogFrame
      title={t(currentTarget ? 'appEditLinkTitle' : 'appInsertLinkTitle')}
      className="format-cells-dialog link-dialog"
      onClose={onClose}
      onConfirm={apply}
      confirmDisabled={!value.trim()}
      extraActions={
        currentTarget ? (
          <button
            type="button"
            onClick={() => {
              onCommand('link-remove')
              onClose()
            }}
          >
            {t('appRemoveLink')}
          </button>
        ) : null
      }
    >
      <label>
        {t('appLinkAddressLabel')}
        <input
          autoFocus
          type="text"
          value={value}
          placeholder={t('appLinkPlaceholder')}
          onChange={(event) => setValue(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter') apply()
          }}
        />
      </label>
    </DialogFrame>
  )
}

function Ribbon({
  activeTab,
  selectionFormat,
  formatPainterActive,
  sheetHasContent,
  sheetProtected,
  workbookProtected,
  passwordProtected,
  spellcheckOn,
  formulaBarVisible,
  crossHighlightVisible,
  pageLayout,
  selectedChart,
  selectedShape,
  selectedTable,
  outlineSummary,
  onCommand,
  onAiRun,
  aiOpen,
  onAiToggle,
  onListNames,
  calcManual,
  queryConnections,
  showFormulas,
  onRefreshPivot,
  onIsSelectionInPivot,
}: {
  readonly activeTab: RibbonTab
  readonly selectionFormat: SelectionFormat | null
  readonly formatPainterActive: boolean
  readonly sheetHasContent: boolean
  readonly sheetProtected: boolean | null
  readonly workbookProtected: boolean | null
  readonly passwordProtected: boolean
  /// Spelling preference echo for the Review ▸ Proofing toggle.
  readonly spellcheckOn: boolean
  /// View > Show echo for the formula bar toggle (app-level, not per sheet).
  readonly formulaBarVisible: boolean
  readonly crossHighlightVisible: boolean
  readonly pageLayout: PageLayoutEcho
  readonly selectedChart: SelectedChartRibbon | null
  readonly selectedShape: SelectedShapeRibbon | null
  readonly selectedTable: SelectedTableRibbon | null
  readonly outlineSummary: { below: boolean; right: boolean }
  readonly onCommand: (command: string) => void
  /// Formula view of the active sheet; the button reads as pressed.
  readonly showFormulas: boolean
  /** Defined names for the Use in Formula menu. */
  readonly onListNames: () => readonly string[]
  /** Manual-recalc mode echo for the Calculation Options menu. */
  readonly calcManual: boolean
  /** The workbook's refreshable web queries, listed under Data ▸ Get data. */
  readonly queryConnections: readonly QueryConnection[]
  /** Open the AI panel and immediately send the given prompt */
  readonly onAiRun: (prompt: string) => void
  /** AI side panel visibility (docs/slides parity: the entry button toggles it) */
  readonly aiOpen: boolean
  readonly onAiToggle: () => void
  readonly onRefreshPivot: () => string | null
  readonly onIsSelectionInPivot: () => boolean
}): React.JSX.Element {
  const { t, lang } = useI18n()
  const [fontColor, setFontColor] = useState('#C00000')
  const [fillColor, setFillColor] = useState('#FFF2CC')
  const [borderColor, setBorderColor] = useState('#000000')
  const {
    families: systemFontFamilies,
    info: fontInfo,
    load: loadSystemFonts,
  } = useSystemFontFamilies()
  const largeMenu = (
    label: string,
    symbol: string,
    title: string,
    options: readonly { value: string; label: string }[],
    onPick: (value: string) => void = onCommand,
  ): React.JSX.Element => (
    <div className="ribbon-tool large" data-tip={title}>
      <span className="tool-icon-row">
        <ToolSymbol symbol={symbol} />
        <CaretIcon />
      </span>
      <span>
        <strong>{label}</strong>
      </span>
      <MenuSelect cover label={label} options={options} onPick={onPick} />
    </div>
  )
  const bigBtn = (
    label: string,
    detail: string,
    symbol: string,
    action: string | (() => void),
    opts?: {
      active?: boolean | undefined
      disabled?: boolean | undefined
      menu?: boolean | undefined
    },
  ): React.JSX.Element => (
    <RibbonButton
      large
      {...(opts?.menu !== undefined ? { menu: opts.menu } : {})}
      {...(opts?.active !== undefined ? { active: opts.active } : {})}
      {...(opts?.disabled !== undefined ? { disabled: opts.disabled } : {})}
      label={label}
      detail={detail}
      symbol={symbol}
      onClick={typeof action === 'string' ? () => onCommand(action) : action}
    />
  )
  const rowBtn = (
    label: string,
    symbol: string,
    cmd: string,
    tip = label,
    opts?: { caret?: boolean; pressed?: boolean },
  ): React.JSX.Element => (
    <button
      className="styles-row as-button"
      aria-pressed={opts?.pressed}
      data-tip={tip}
      onClick={() => onCommand(cmd)}
    >
      <ToolSymbol symbol={symbol} />
      {label}
      {opts?.caret ? <CaretIcon /> : null}
    </button>
  )
  const rowMenu = (
    label: string,
    symbol: string,
    tip: string,
    options: readonly { value: string; label: string }[],
    onPick: (value: string) => void = onCommand,
    asButton = false,
  ): React.JSX.Element => {
    const inner = (
      <>
        <ToolSymbol symbol={symbol} />
        {label}
        <CaretIcon />
        <MenuSelect cover label={label} options={options} onPick={onPick} />
      </>
    )
    return asButton ? (
      <div className="styles-row as-button" data-tip={tip}>
        {inner}
      </div>
    ) : (
      <span className="styles-row" data-tip={tip}>
        {inner}
      </span>
    )
  }
  const checkBtn = (
    label: string,
    checked: boolean | undefined,
    cmd: string,
    tip = label,
  ): React.JSX.Element => (
    <button className="check-item" data-tip={tip} onClick={() => onCommand(cmd)}>
      <i className="check-box">{checked ? '✓' : ''}</i>
      {label}
    </button>
  )
  const iconBtn = (
    symbol: string,
    tip: string,
    cmd: string,
    opts?: {
      active?: boolean | undefined
      disabled?: boolean | undefined
      keepFocus?: boolean
      kbd?: string
    },
  ): React.JSX.Element => (
    <button
      data-tip={tip}
      data-tip-kbd={opts?.kbd}
      aria-label={tip}
      className={opts?.active ? 'is-active' : undefined}
      disabled={opts?.disabled}
      onMouseDown={opts?.keepFocus ? keepCellEditorFocus : undefined}
      onClick={() => onCommand(cmd)}
    >
      <ToolSymbol symbol={symbol} />
    </button>
  )
  const compactMenu = (
    label: string,
    symbol: string,
    tip: string,
    options: readonly { value: string; label: string; icon?: React.ReactNode }[],
    onPick: (value: string) => void = onCommand,
    showLabel = true,
  ): React.JSX.Element => (
    <MenuSelect
      className="select-like compact"
      label={tip}
      data-tip={tip}
      display={
        showLabel ? (
          <>
            <ToolSymbol symbol={symbol} /> {label}
          </>
        ) : (
          <ToolSymbol symbol={symbol} />
        )
      }
      options={options}
      onPick={onPick}
    />
  )
  if (activeTab === 'Chart Design') {
    const canConvert = Boolean(selectedChart?.convertible && selectedChart.canEdit)
    const canEditChart = Boolean(selectedChart?.canEdit)
    const labelValue = selectedChart?.isPie ? 'percent' : 'value'
    const activeLabels = selectedChart?.dataLabels ?? 'none'
    const activeLegend = selectedChart?.legend ?? 'none'
    const check = (on: boolean): string => (on ? ' ✓' : '')
    const elementOptions = [
      { value: 'chart-element-title', label: t('appChartElTitle') },
      ...(selectedChart?.hasAxes
        ? [
            {
              value: 'chart-element-axis-cat',
              label: t('appChartElAxisCat') + check(Boolean(selectedChart.axisTitles?.category)),
            },
            {
              value: 'chart-element-axis-val',
              label: t('appChartElAxisVal') + check(Boolean(selectedChart.axisTitles?.value)),
            },
          ]
        : []),
      ...(selectedChart?.canLabel
        ? [
            ...(selectedChart.isPie
              ? [
                  {
                    value: 'chart-labels:category-percent',
                    label:
                      t('appChartElLabelsNamePct') + check(activeLabels === 'category-percent'),
                  },
                ]
              : []),
            {
              value: `chart-labels:${labelValue}`,
              label:
                t(selectedChart.isPie ? 'appChartElLabelsPct' : 'appChartElLabelsValues') +
                check(activeLabels === labelValue),
            },
            {
              value: 'chart-labels:none',
              label: t('appChartElLabelsNone') + check(activeLabels === 'none'),
            },
          ]
        : []),
      ...(
        [
          ['right', 'appChartElLegendRight'],
          ['top', 'appChartElLegendTop'],
          ['bottom', 'appChartElLegendBottom'],
          ['left', 'appChartElLegendLeft'],
          ['none', 'appChartElLegendNone'],
        ] as const
      ).map(([pos, key]) => ({
        value: `chart-legend:${pos}`,
        label: t(key) + check(activeLegend === pos),
      })),
    ]
    const layoutLabels = t(selectedChart?.isPie ? 'appLayoutLabelsNamePct' : 'appLayoutLabelsValue')
    const layoutOptions = [
      { value: 'chart-layout:1', label: t('appLayout1', { labels: layoutLabels }) },
      { value: 'chart-layout:2', label: t('appLayout2', { labels: layoutLabels }) },
      { value: 'chart-layout:3', label: t('appLayout3') },
      { value: 'chart-layout:4', label: t('appLayout4', { labels: layoutLabels }) },
    ]
    const colorOptions = (
      [
        ['office', 'appColorsOffice'],
        ['blue', 'appColorsBlue'],
        ['green', 'appColorsGreen'],
        ['warm', 'appColorsWarm'],
        ['gray', 'appColorsGray'],
      ] as const
    ).map(([id, key]) => ({ value: `chart-colors:${id}`, label: t(key) }))
    const canRecolor =
      canEditChart &&
      ((selectedChart?.isPie ? selectedChart.categoryCount : selectedChart?.seriesCount) ?? 0) > 0
    const stackable =
      canEditChart && ['column', 'bar', 'line', 'area'].includes(selectedChart?.currentType ?? '')
    const activeGrouping =
      selectedChart?.grouping === 'stacked' || selectedChart?.grouping === 'percentStacked'
        ? selectedChart.grouping
        : 'clustered'
    const groupingOptions = (
      [
        ['clustered', 'appGroupingClustered'],
        ['stacked', 'appGroupingBtn'],
        ['percentStacked', 'appGroupingPercent'],
      ] as const
    ).map(([g, key]) => ({
      value: `chart-grouping:${g}`,
      label: t(key) + check(activeGrouping === g),
    }))
    const noop = () => {}
    return (
      <div className="ribbon" data-ribbon-body="">
        <RibbonGroup label={t('appGroupChartLayouts')}>
          {canEditChart
            ? largeMenu(t('appAddChartElement'), '📊', t('appAddChartElementTitle'), elementOptions)
            : bigBtn(t('appAddChartElement'), t('appSelectEditableChart'), '📊', noop, {
                menu: true,
                disabled: true,
              })}
          {canEditChart
            ? largeMenu(t('appQuickLayout'), '▦', t('appQuickLayoutTitle'), layoutOptions)
            : bigBtn(t('appQuickLayout'), t('appSelectEditableChart'), '▦', noop, {
                menu: true,
                disabled: true,
              })}
          {canRecolor
            ? largeMenu(
                t('appChangeColors'),
                '🎨',
                t(selectedChart?.isPie ? 'appRecolorSlices' : 'appRecolorSeries'),
                colorOptions,
              )
            : bigBtn(t('appChangeColors'), t('appSelectEditableChart'), '🎨', noop, {
                disabled: true,
              })}
        </RibbonGroup>
        <RibbonGroup label={t('appChangeChartType')}>
          {(
            [
              ['column', 'appChartColumn'],
              ['bar', 'appChartBar'],
              ['line', 'appChartLine'],
              ['area', 'appChartTypeArea'],
              ['pie', 'appChartPie'],
              ['doughnut', 'appChartDoughnut'],
            ] as const
          ).map(([type, labelKey]) => (
            <RibbonButton
              key={type}
              large
              label={t(labelKey)}
              detail={
                selectedChart?.currentType === type
                  ? t('appCurrentType')
                  : canConvert
                    ? t('appChangeChartType')
                    : t('appScatterKeepType')
              }
              symbol={type === 'line' || type === 'area' ? '🗠' : '📊'}
              active={selectedChart?.currentType === type}
              disabled={!canConvert}
              onClick={() => onCommand(`chart-type-${type}`)}
            />
          ))}
          {stackable
            ? largeMenu(t('appGroupingBtn'), '▤', t('appGroupingTitle'), groupingOptions)
            : null}
        </RibbonGroup>
        <RibbonGroup label={t('appTabData')}>
          {bigBtn(t('appSelectDataBtn'), t('appSeriesNamesRanges'), '📊', 'chart-select-data', {
            disabled: !canEditChart,
          })}
          {bigBtn(
            t('appSwitchRowColumn'),
            t('appSwitchRowColumnDetail'),
            '⇄',
            'chart-switch-row-col',
            { disabled: !canEditChart || (selectedChart?.categoryCount ?? 0) === 0 },
          )}
          {bigBtn(t('appFormatPane'), t('appFormatPaneDetail'), '🎨', 'chart-format-pane', {
            disabled: !canEditChart,
          })}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupChartActions')}>
          {bigBtn(
            t('appDeleteChart'),
            selectedChart?.title ?? t('appRemoveFromSheet'),
            '🗑',
            'chart-delete',
          )}
        </RibbonGroup>
      </div>
    )
  }

  if (activeTab === 'Shape Format' || activeTab === 'Picture Format') {
    const paintSwatch = (color: string | undefined): string =>
      color === undefined || color === 'none' ? 'transparent' : color
    const hasPaint = (color: string | undefined): color is string =>
      color !== undefined && color !== 'none'
    const zOrder = (prefix: 'front' | 'back') => [
      {
        value: `visual:z:${prefix}`,
        label: t(prefix === 'front' ? 'appVisualBringToFront' : 'appVisualSendToBack'),
      },
      {
        value: `visual:z:${prefix === 'front' ? 'forward' : 'backward'}`,
        label: t(prefix === 'front' ? 'appVisualBringForward' : 'appVisualSendBackward'),
      },
    ]
    const alignOptions = (
      [
        ['align:left', 'appVisualAlignLeft'],
        ['align:center', 'appVisualAlignCenter'],
        ['align:right', 'appVisualAlignRight'],
        ['align:top', 'appVisualAlignTop'],
        ['align:middle', 'appVisualAlignMiddle'],
        ['align:bottom', 'appVisualAlignBottom'],
        ['distribute:horizontal', 'appVisualDistributeH'],
        ['distribute:vertical', 'appVisualDistributeV'],
      ] as const
    ).map(([cmd, key]) => ({ value: `visual:${cmd}`, label: t(key) }))
    const rotateOptions = (
      [
        ['rotate:cw', 'appVisualRotateCw'],
        ['rotate:ccw', 'appVisualRotateCcw'],
        ['flip:v', 'appVisualFlipV'],
        ['flip:h', 'appVisualFlipH'],
      ] as const
    ).map(([cmd, key]) => ({ value: `visual:${cmd}`, label: t(key) }))
    return (
      <div className="ribbon" data-ribbon-body="">
        {selectedShape && (
          <RibbonGroup label={t('appGroupShapeStyles')}>
            {(
              [
                ['appShapeFill', '◧', selectedShape.fillColor, 'dlgFcNoFill', 'shape-fill'],
                [
                  'appShapeOutline',
                  '◻',
                  selectedShape.lineColor,
                  'appShapeNoOutline',
                  'shape-outline',
                ],
              ] as const
            ).map(([labelKey, sym, color, autoKey, cmdPrefix]) => (
              <ColorDropdown
                key={cmdPrefix}
                label={t(labelKey)}
                data-tip={t(labelKey)}
                split={hasPaint(color)}
                display={
                  <span className="swatch-letter">
                    <ToolSymbol symbol={sym} />
                    <i style={{ background: paintSwatch(color) }} />
                  </span>
                }
                value={hasPaint(color) ? color : '#FFFFFF'}
                auto={t(autoKey)}
                onPick={(hex) => onCommand(`${cmdPrefix}:${hex ?? 'none'}`)}
              />
            ))}
            {bigBtn(t('appDeleteShape'), t('appRemoveFromSheet'), '🗑', 'shape-delete')}
          </RibbonGroup>
        )}
        <RibbonGroup label={t('appGroupArrange')}>
          {largeMenu(t('appVisualBringToFront'), '⬆', t('appVisualBringToFront'), zOrder('front'))}
          {largeMenu(t('appVisualSendToBack'), '⬇', t('appVisualSendToBack'), zOrder('back'))}
          {largeMenu(t('appVisualAlign'), '⫴', t('appVisualAlignTitle'), alignOptions)}
          {largeMenu(t('appVisualRotate'), '⟳', t('appVisualRotateTitle'), rotateOptions)}
        </RibbonGroup>
        <RibbonGroup label={t('dlgFcSize')}>
          {bigBtn(t('appVisualSizeProperties'), '', '⤢', 'visual:size')}
          {bigBtn(t('appVisualEditAltText'), '', 'Alt', 'visual:alt-text')}
        </RibbonGroup>
      </div>
    )
  }
  if (activeTab === 'Table Design') {
    const table = selectedTable
    const option = (key: TableOptionKey, label: string): React.JSX.Element => (
      <button
        className="check-item"
        data-tip={label}
        disabled={!table}
        onClick={() => onCommand(`table-option:${key}:${table?.[key] ? 0 : 1}`)}
      >
        <i className="check-box">{table?.[key] ? '\u2713' : ''}</i>
        {label}
      </button>
    )
    return (
      <div className="ribbon" data-ribbon-body="">
        <RibbonGroup label={t('dlgSizeProperties')}>
          <div className="row-stack table-name-field">
            <label className="table-name-label">{t('appTableNameLabel')}</label>
            <TableNameInput
              key={table?.key ?? ''}
              name={table?.name ?? ''}
              onCommit={(name) => onCommand(`table-rename:${name}`)}
            />
          </div>
          {bigBtn(t('appResizeTable'), table?.rangeA1 ?? '', '⤢', 'table-resize-open', {
            disabled: !table,
          })}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupTableTools')}>
          {bigBtn(t('appRemoveDuplicates'), t('appInSelection'), '⧉', 'remove-duplicates-open')}
          {bigBtn(t('appConvertToRange'), table?.name ?? '', '▦', 'table-convert-range', {
            disabled: !table,
          })}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupTableStyleOptions')}>
          <div className="row-stack table-options">
            {option('headerRow', t('appTableOptHeaderRow'))}
            {option('totalsRow', t('appTableOptTotalRow'))}
            {option('bandedRows', t('appTableOptBandedRows'))}
          </div>
          <div className="row-stack table-options">
            {option('firstColumn', t('appTableOptFirstColumn'))}
            {option('lastColumn', t('appTableOptLastColumn'))}
            {option('bandedColumns', t('appTableOptBandedColumns'))}
          </div>
          <div className="row-stack table-options">
            {option('filterButton', t('appTableOptFilterButton'))}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupTableStyles')}>
          <TableStyleGallery
            current={table?.style ?? null}
            onPick={(style) => onCommand(`table-style:${style}`)}
          />
        </RibbonGroup>
      </div>
    )
  }

  if (activeTab === 'Insert') {
    const chartGridItems = [
      ['column', 'appChartColumn', '▮▬'],
      ['bar', 'appChartBar', '▤'],
      ['line', 'appChartLine', '📈'],
      ['area', 'appChartTypeArea', '◪'],
      ['pie', 'appChartPie', '◔'],
      ['scatter', 'appChartScatter', '∴'],
      ['radar', 'appChartRadar', '✳'],
      ['doughnut', 'appChartDoughnut', '◍'],
      ['combo', 'appChartCombo', '𝄜'],
    ] as const
    return (
      <div className="ribbon" data-ribbon-body="">
        <RibbonGroup label={t('dlgSheetInsertWorksheet')}>
          <div className="row-stack">
            {rowBtn(t('dlgSheetAdd'), '⊞', 'insert-sheet')}
            {rowBtn(t('dlgSheetDuplicate'), '⧉', 'duplicate-sheet')}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupTables')}>
          {bigBtn(t('appPivotTable'), t('appFromSelection'), '⊞', 'pivot-open')}
          {bigBtn(t('appEditPivotTable'), t('appChangeFields'), '⊞', 'pivot-edit')}
          {bigBtn(t('appTableBtn'), t('appRealExcelTable'), '▦', 'format-as-table')}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupIllustrations')}>
          {bigBtn(t('appPictures'), t('appPictureTypes'), '🖼', 'insert-picture')}
          <div className="row-stack">
            <span className="styles-row" data-tip={t('appInsertShapeTitle')}>
              <ToolSymbol symbol="◇" />
              {t('appShapes')}
              <CaretIcon />
              <ShapeGallerySelect
                label={t('appShapes')}
                onPick={(prst) => onCommand(`insert-shape:${prst}`)}
              />
            </span>
            {rowBtn(t('appIcons'), '✧', 'insert-icons')}
            {rowBtn(t('appScreenshot'), '⧉', 'insert-screenshot')}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupCheckbox')}>
          {bigBtn(t('appGroupCheckbox'), t('appAtSelection'), '☑', 'insert-checkbox')}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupCharts')}>
          {bigBtn(t('dlgRecoTitle'), t('appFromSelection'), '📊', 'recommended-charts-open')}
          <div className="chart-grid">
            {chartGridItems.map(([type, key, sym]) => {
              const tip = t('appChartGridTitle', { type: t(key) })
              return (
                <button
                  key={type}
                  data-tip={tip}
                  aria-label={tip}
                  onClick={() => onCommand(`insert-chart:${type}`)}
                >
                  <ToolSymbol symbol={sym} />
                </button>
              )
            })}
          </div>
          {largeMenu(
            t('appPivotChart'),
            '🗠',
            onIsSelectionInPivot() ? t('appPivotChartHintIn') : t('appPivotChartHintOut'),
            (
              [
                ['column', 'appChartColumn'],
                ['bar', 'appChartBar'],
                ['line', 'appChartLine'],
                ['pie', 'appChartPie'],
                ['doughnut', 'appChartDoughnut'],
                ['radar', 'appChartRadar'],
              ] as const
            ).map(([type, key]) => ({ value: `insert-pivot-chart:${type}`, label: t(key) })),
          )}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupSparklines')}>
          {largeMenu(t('appGroupSparklines'), '〜', t('appSparklinesTitle'), [
            { value: 'sparkline:line', label: t('appSparkLine') },
            { value: 'sparkline:column', label: t('appSparkColumn') },
            { value: 'sparkline:stacked', label: t('appSparkWinLoss') },
          ])}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupFilters')}>
          <div className="row-stack">
            {rowBtn(
              t('appSlicer'),
              '▥',
              'slicer-open',
              onIsSelectionInPivot() ? t('appSlicerHintIn') : t('appSlicerHintOut'),
            )}
            {rowBtn(
              t('appTimeline'),
              '🕒',
              'timeline-open',
              onIsSelectionInPivot() ? t('appTimelineHintIn') : t('appTimelineHintOut'),
            )}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupLinks')}>
          {bigBtn(t('appLink'), t('appAtSelection'), '🔗', 'link-open')}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupComments')}>
          {bigBtn(t('appNewComment'), t('appAtSelection'), '🗨', 'note-open')}
        </RibbonGroup>
        <RibbonGroup label={t('dlgFnCatText')}>
          {bigBtn(t('appTextBox'), t('appAtSelection'), 'A', 'insert-textbox')}
          {bigBtn(t('dlgHfTitle'), t('appPrintedPages'), '🗎', 'header-footer-open')}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupSymbols')}>
          <div className="row-stack">
            {rowBtn(t('appEquation'), 'π', 'insert-equation')}
            {rowBtn(t('appSymbol'), 'Ω', 'insert-symbol')}
          </div>
        </RibbonGroup>
      </div>
    )
  }

  if (activeTab === 'Page Layout') {
    const fitOptions = (axis: 'width' | 'height') => {
      const current = String(
        (axis === 'width' ? pageLayout.fitToWidth : pageLayout.fitToHeight) ?? 0,
      )
      const options = [
        { value: '0', label: t('appCalcAuto') },
        ...[1, 2, 3, 4, 5].map((pages) => ({
          value: String(pages),
          label: t(pages === 1 ? 'appFitPage1' : 'appFitPagesN', { count: pages }),
        })),
      ]
      return (
        <MenuSelect
          className="select-like compact"
          label={`Fit to ${axis}`}
          data-tip={axis === 'width' ? t('appWidth') : t('appHeight')}
          value={current}
          display={options.find((option) => option.value === current)?.label ?? current}
          options={options}
          onPick={(value) => onCommand(`page-layout:fit-${axis}:${value}`)}
        />
      )
    }
    const marginLabels = {
      normal: t('appMarginNormal'),
      wide: t('appMarginWide'),
      narrow: t('appMarginNarrow'),
    } as const
    return (
      <div className="ribbon" data-ribbon-body="">
        <RibbonGroup label={t('appGroupThemes')}>
          {largeMenu(
            t('appGroupThemes'),
            '🎨',
            t('appThemesTitle'),
            THEME_PRESETS.map((preset) => ({
              value: `page-layout:theme:${preset.id}`,
              label: preset.name,
            })),
          )}
          <div className="row-stack">
            {rowMenu(
              t('appColors'),
              '▤',
              t('appThemeColorsTitle'),
              COLOR_SCHEMES.map((s) => ({
                value: `page-layout:theme-colors:${s.id}`,
                label: s.name,
              })),
            )}
            {rowMenu(
              t('appFonts'),
              'A',
              t('appThemeFontsTitle'),
              FONT_SCHEMES.map((s) => ({
                value: `page-layout:theme-fonts:${s.id}`,
                label: s.name,
              })),
            )}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupPageSetup')}>
          {largeMenu(
            t('appMargins'),
            '⿴',
            t('appMarginsTitle', {
              value: pageLayout.margins ? marginLabels[pageLayout.margins] : t('appAsSavedInFile'),
            }),
            [
              { value: 'page-layout:margins:normal', label: t('appMarginNormal') },
              { value: 'page-layout:margins:wide', label: t('appMarginWide') },
              { value: 'page-layout:margins:narrow', label: t('appMarginNarrow') },
            ],
          )}
          {largeMenu(
            t('appOrientationLabel'),
            '⤢',
            t('appOrientationTitle', {
              value: pageLayout.orientation
                ? t(pageLayout.orientation === 'portrait' ? 'appPortrait' : 'appLandscape')
                : t('appAsSavedInFile'),
            }),
            [
              { value: 'page-layout:orientation:portrait', label: t('appPortrait') },
              { value: 'page-layout:orientation:landscape', label: t('appLandscape') },
            ],
          )}
          {largeMenu(
            t('dlgFcSize'),
            '▭',
            t('dlgPrintPaper'),
            (
              [
                [1, 'Letter'],
                [5, 'Legal'],
                [3, 'Tabloid'],
                [7, 'Executive'],
                [8, 'A3'],
                [9, 'A4'],
                [11, 'A5'],
              ] as const
            ).map(([id, label]) => ({ value: `page-layout:paper:${id}`, label })),
          )}
          {largeMenu(
            t('appPrintArea'),
            '⬚',
            pageLayout.printArea
              ? t('appPrintAreaTitle', { area: pageLayout.printArea })
              : t('appPrintAreaFromSelection'),
            [
              { value: 'page-layout:print-area:set', label: t('appSetPrintArea') },
              { value: 'page-layout:print-area:clear', label: t('appClearPrintArea') },
            ],
          )}
          {largeMenu(t('appBreaks'), '┆', t('appBreaksTitle'), [
            { value: 'page-layout:breaks:insert', label: t('appInsertPageBreak') },
            { value: 'page-layout:breaks:remove', label: t('appRemovePageBreak') },
            { value: 'page-layout:breaks:reset', label: t('appResetAllPageBreaks') },
          ])}
          {largeMenu(
            t('appPrintTitlesLabel'),
            '▤',
            pageLayout.printTitles
              ? t('appPrintTitlesTitle', { rows: pageLayout.printTitles })
              : t('appPrintTitlesHint'),
            [
              { value: 'page-layout:print-titles:first-row', label: t('appRepeatRow1') },
              { value: 'page-layout:print-titles:selection', label: t('appRepeatSelectedRows') },
              { value: 'page-layout:print-titles:clear', label: t('appClearPrintTitles') },
            ],
          )}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupScaleToFit')}>
          <div className="row-stack">
            <label className="styles-row" data-tip={t('appWidth')}>
              <ToolSymbol symbol="↔" />
              {t('appWidth')}:{fitOptions('width')}
            </label>
            <label className="styles-row" data-tip={t('appHeight')}>
              <ToolSymbol symbol="↕" />
              {t('appHeight')}:{fitOptions('height')}
            </label>
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupSheetOptions')}>
          <div className="check-column">
            <span className="check-head">{t('appGridlines')}</span>
            {checkBtn(
              t('appTabView'),
              pageLayout.showGridlines,
              'toggle-gridlines',
              t('appGridlines'),
            )}
            {checkBtn(
              t('print'),
              pageLayout.printGridlines,
              `page-layout:print-gridlines:${pageLayout.printGridlines ? '0' : '1'}`,
              t('dlgPrintGridlines'),
            )}
          </div>
          <div className="check-column">
            <span className="check-head">{t('appHeadings')}</span>
            {checkBtn(
              t('appTabView'),
              pageLayout.showHeadings,
              'toggle-headings',
              t('appHeadings'),
            )}
            {checkBtn(
              t('print'),
              pageLayout.printHeadings,
              `page-layout:print-headings:${pageLayout.printHeadings ? '0' : '1'}`,
              t('dlgPrintHeadings'),
            )}
          </div>
        </RibbonGroup>
      </div>
    )
  }

  if (activeTab === 'Formulas') {
    const definedNames = onListNames()
    const functionCategory = (label: string, symbol: string, category: string) =>
      bigBtn(
        label,
        category === 'All' ? t('appBrowseCatalog') : t('appBrowseCatalogFiltered'),
        symbol,
        `insert-function-open:${category}`,
        { menu: true },
      )
    return (
      <div className="ribbon" data-ribbon-body="">
        <RibbonGroup label={t('appGroupFunctionLibrary')}>
          {bigBtn(t('appInsertFunction'), t('appBrowseCatalog'), 'ƒx', 'insert-function-open')}
          {largeMenu(t('appAutoSum'), 'Σ', t('appAutoSumTitle'), autoSumOptions(t), (value) =>
            onCommand(`autofn:${value}`),
          )}
          {functionCategory(t('appFnCatRecentlyUsed'), '🕘', 'All')}
          {functionCategory(t('dlgFnCatFinancial'), '$', 'Financial')}
          {functionCategory(t('dlgFnCatLogical'), '?', 'Logical')}
          {functionCategory(t('dlgFnCatText'), 'A', 'Text')}
          {functionCategory(t('dlgFnCatDateTime'), '🕐', 'Date & Time')}
          {functionCategory(t('appFnCatLookup'), '🔍', 'Lookup')}
          {functionCategory(t('appFnCatMathTrig'), 'θ', 'Math')}
          {functionCategory(t('appFnCatMore'), '⋯', 'All')}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupDefinedNames')}>
          {bigBtn(t('dlgNmTitle'), t('appNameManagerDetail'), '🏷', 'name-manager-open')}
          <div className="row-stack">
            {rowBtn(t('appDefineName'), '🏷', 'name-manager-open', t('appDefineName'), {
              caret: true,
            })}
            {rowMenu(
              t('appUseInFormula'),
              'ƒ',
              t('appUseInFormulaTitle'),
              definedNames.length > 0
                ? definedNames.map((name) => ({ value: `use-in-formula:${name}`, label: name }))
                : [{ value: 'name-manager-open', label: t('appNoNamesYet') }],
            )}
            {rowMenu(t('appCreateFromSelection'), '⊞', t('appCreateFromSelectionTitle'), [
              { value: 'create-names:top', label: t('appCreateNamesTopRow') },
              { value: 'create-names:left', label: t('appCreateNamesLeftCol') },
            ])}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupFormulaAuditing')}>
          <div className="row-stack">
            {rowBtn(t('appTracePrecedents'), '⇢', 'trace-precedents', t('appTracePrecedentsTitle'))}
            {rowBtn(t('appTraceDependents'), '⇠', 'trace-dependents', t('appTraceDependentsTitle'))}
            {rowBtn(t('appRemoveArrows'), '⌫', 'remove-arrows', t('appRemoveArrowsTitle'))}
          </div>
          <RibbonButton
            large
            active={showFormulas}
            label={t('appShowFormulas')}
            detail={t('appShowFormulasDetail')}
            symbol="ƒ"
            onClick={() => onCommand('toggle-show-formulas')}
          />
          {bigBtn(t('appErrorChecking'), t('appErrorCheckingDetail'), '⚠', 'error-checking')}
          {bigBtn(t('appWatchWindow'), t('appWatchWindowDetail'), '👓', 'watch-window')}
          {bigBtn(t('appLinksPanel'), t('appLinksPanelDetail'), '🔗', 'external-links-panel')}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupCalculation')}>
          {largeMenu(t('appCalculationOptions'), '🧮', t('appCalculationOptionsTitle'), [
            { value: 'calc-mode:auto', label: t('appCalcAuto') + (calcManual ? '' : ' ✓') },
            { value: 'calc-mode:manual', label: t('appCalcManual') + (calcManual ? ' ✓' : '') },
          ])}
          <div className="row-stack">
            {rowBtn(t('appCalculateNow'), '⟳', 'calculate-now', t('appCalculateNowTitle'))}
            {rowBtn(t('appCalculateSheet'), '▦', 'calculate-sheet', t('appCalculateSheetTitle'))}
          </div>
        </RibbonGroup>
      </div>
    )
  }

  if (activeTab === 'Data') {
    return (
      <div className="ribbon" data-ribbon-body="">
        <RibbonGroup label={t('appPivotTable')}>
          {bigBtn(t('appPivotTable'), t('appOoxmlPivot'), '⊞', 'pivot-open')}
          {bigBtn(
            t('appRefresh'),
            onIsSelectionInPivot() ? t('appRefreshHintIn') : t('appRefreshHintOut'),
            '⟳',
            () => {
              const err = onRefreshPivot()
              if (err) onCommand(`error:${err}`)
            },
          )}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupGetData')}>
          <div className="row-stack">
            {rowBtn(t('appFromTextCsv'), '🗎', 'import-csv', t('appFromTextCsvTitle'))}
            {rowBtn(t('appMergeWorkbooks'), '⧉', 'merge-workbooks', t('appMergeWorkbooksTip'))}
            {rowBtn(t('appRefreshAll'), '⟳', 'refresh-all', t('appRefreshAllTitle'))}
          </div>
          <div className="row-stack">
            {queryConnections.length > 0
              ? rowMenu(
                  t('appRefreshQuery'),
                  '⟳',
                  t('appQueryConnectionsTitle'),
                  queryConnections.map((c) => ({
                    value: `query-refresh:${c.id}`,
                    label: `${c.name} — ${queryConnectionHost(c.source)}`,
                  })),
                )
              : null}
            {rowBtn(t('dlgQueriesTitle'), '⇄', 'queries-open', t('appQueriesConnectionsTitle'))}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupSortFilter')}>
          {largeMenu(t('appSort'), '⇅', t('appSortSelectionTitle'), [
            { value: 'sort:asc', label: t('appSortAToZ') },
            { value: 'sort:desc', label: t('appSortZToA') },
            { value: 'sort-custom-open', label: t('appCustomSort') },
          ])}
          {bigBtn(
            t('appFilter'),
            platformShortcuts(t('appFilterToggleDetail')),
            '▽',
            'filter-toggle',
          )}
          <div className="row-stack">
            {rowBtn(t('clear'), '⊘', 'filter-clear', t('appClearFilterTitle'))}
            {rowBtn(t('appReapply'), '↻', 'filter-reapply', t('appReapplyTitle'))}
            {rowBtn(t('appAdvanced'), '▽', 'filter-advanced', t('appAdvancedFilterTitle'))}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupDataTools')}>
          {largeMenu(t('appTextToColumns'), '⇶', t('appTextToColumnsTitle'), [
            { value: 'text-to-columns:2', label: t('appSplitByComma') },
            { value: 'text-to-columns:4', label: t('appSplitBySemicolon') },
            { value: 'text-to-columns:8', label: t('appSplitBySpace') },
            { value: 'text-to-columns:1', label: t('appSplitByTab') },
          ])}
          {bigBtn(t('appFlashFill'), t('appFlashFillDetail'), '⚡', 'flash-fill')}
          {bigBtn(t('appRemoveDuplicates'), t('appInSelection'), '⧉', 'remove-duplicates-open')}
          {bigBtn(t('appDataValidation'), t('appRulesPanel'), '✓', 'dv-open', { menu: true })}
          {bigBtn(t('appConsolidate'), t('appCombineRanges'), '⊕', 'consolidate-open')}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupForecast')}>
          {largeMenu(t('appWhatIfAnalysis'), '❔', t('appWhatIfTitle'), [
            { value: 'goal-seek-open', label: t('appGoalSeek') },
            { value: 'data-table-open', label: t('appDataTable') },
          ])}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupOutline')}>
          {largeMenu(t('appOutlineGroup'), '⊟', t('appOutlineGroupTitle'), [
            { value: 'outline-group:rows', label: t('appGroupRows') },
            { value: 'outline-group:cols', label: t('appGroupCols') },
            { value: 'outline-hide-detail:rows', label: t('appHideDetailRows') },
            { value: 'outline-hide-detail:cols', label: t('appHideDetailCols') },
            {
              value: 'outline-summary-below',
              label: `${outlineSummary.below ? '✓ ' : ''}${t('appOutlineSummaryBelow')}`,
            },
            {
              value: 'outline-summary-right',
              label: `${outlineSummary.right ? '✓ ' : ''}${t('appOutlineSummaryRight')}`,
            },
          ])}
          {largeMenu(t('appOutlineUngroup'), '⊞', t('appOutlineUngroupTitle'), [
            { value: 'outline-ungroup:rows', label: t('appUngroupRows') },
            { value: 'outline-ungroup:cols', label: t('appUngroupCols') },
            { value: 'outline-show-detail:rows', label: t('appShowDetailRows') },
            { value: 'outline-show-detail:cols', label: t('appShowDetailCols') },
            { value: 'outline-clear', label: t('appClearOutline') },
          ])}
          {bigBtn(t('appSubtotal'), t('appSubtotalDetail'), '∑', 'subtotal-open')}
        </RibbonGroup>
      </div>
    )
  }

  if (activeTab === 'View') {
    return (
      <div className="ribbon" data-ribbon-body="">
        <RibbonGroup label={t('appGroupWorkbookViews')}>
          {bigBtn(
            t('appNormalView'),
            t('appCurrentViewTitle'),
            '▦',
            () => {
              if (pageLayout.pageBreakPreview === true) onCommand('toggle-page-break-preview')
            },
            { active: pageLayout.pageBreakPreview !== true },
          )}
          {bigBtn(
            t('appPageBreakPreview'),
            t('appPageBreakPreviewTitle'),
            '┆',
            () => {
              if (pageLayout.pageBreakPreview !== true) onCommand('toggle-page-break-preview')
            },
            { active: pageLayout.pageBreakPreview === true },
          )}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupShow')}>
          <div className="check-column check-column-view">
            {checkBtn(t('appGridlines'), pageLayout.showGridlines, 'toggle-gridlines')}
            {checkBtn(t('appFormulaBar'), formulaBarVisible, 'toggle-formula-bar')}
            {checkBtn(t('appHeadings'), pageLayout.showHeadings, 'toggle-headings')}
          </div>
          <div className="check-column">
            {checkBtn(t('appRightToLeft'), pageLayout.rightToLeft, 'toggle-right-to-left')}
            {checkBtn(t('appCrossHighlight'), crossHighlightVisible, 'toggle-cross-highlight')}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appZoomLabel')}>
          {largeMenu(
            t('appZoomLabel'),
            '🔍',
            t('appZoomSheetTitle'),
            [50, 75, 100, 125, 150, 200].map((pct) => ({ value: `zoom:${pct}`, label: `${pct}%` })),
          )}
          {bigBtn('100%', t('appResetZoom'), '⊙', 'zoom-reset')}
          {bigBtn(t('appZoomToSelection'), t('appZoomToSelectionDetail'), '⌖', 'zoom-to-selection')}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupWindow')}>
          {largeMenu(t('appFreezePanes'), '❄', t('appFreezeTitle'), [
            { value: 'freeze-here', label: t('appFreezeAtSelection') },
            { value: 'freeze-top-row', label: t('appFreezeTopRow') },
            { value: 'freeze-first-col', label: t('appFreezeFirstCol') },
            { value: 'unfreeze', label: t('appUnfreeze') },
          ])}
        </RibbonGroup>
      </div>
    )
  }

  if (activeTab === 'Review') {
    return (
      <div className="ribbon" data-ribbon-body="">
        <RibbonGroup label={t('appGroupProofing')}>
          {bigBtn(t('appSpellTitle'), t('appSpellBtnDetail'), '✓', 'spell-check')}
          {bigBtn(
            t('appWorkbookStatsLabel'),
            t('appSheetsCellsFormulas'),
            '🧮',
            'workbook-statistics',
          )}
          <div className="row-stack">
            {rowBtn(
              t('appSpellToggle'),
              spellcheckOn ? '✓' : '○',
              'spellcheck-toggle',
              t('appSpellToggleTip'),
              { pressed: spellcheckOn },
            )}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupLanguage')}>
          {largeMenu(
            t('appTranslate'),
            '文',
            t('appTranslateTitle'),
            TRANSLATE_LANGUAGES.map((language) => ({ value: language, label: language })),
            (language) => onAiRun(t('appTranslatePrompt', { language })),
          )}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupComments')}>
          {bigBtn(t('appNewComment'), t('appNewCommentDetail'), '🗨', 'comment-new')}
          {bigBtn(t('delete'), t('appCommentAtSelection'), '🗑', 'comment-delete')}
          <div className="row-stack">
            {rowBtn(t('appPrevious'), '←', 'comment-prev', t('appNotePrevTitle'))}
            {rowBtn(t('appNext'), '→', 'comment-next', t('appNoteNextTitle'))}
            {rowBtn(
              t('appShowComments'),
              '🗨',
              'comments-pane-toggle',
              t('appShowCommentsPaneTitle'),
            )}
          </div>
        </RibbonGroup>
        <RibbonGroup label={t('appGroupNotes')}>
          {largeMenu(t('appGroupNotes'), '🗒', t('appNotesDetail'), [
            { value: 'note-open', label: t('appNewNote') },
            { value: 'note-insert-picture', label: t('appNoteInsertPicture') },
            { value: 'note-show-toggle', label: t('appShowHideNote') },
            { value: 'note-show-all', label: t('appShowAllNotes') },
            { value: 'notes-convert', label: t('appConvertToNotes') },
            { value: 'note-pictures-pane-toggle', label: t('appNotePicturesToggle') },
          ])}
        </RibbonGroup>
        <RibbonGroup label={t('appGroupProtection')}>
          {bigBtn(
            t(sheetProtected ? 'appUnprotectSheet' : 'appProtectSheet'),
            t(sheetProtected === null ? 'appOpenFileFirst' : 'appProtectSheetDetail'),
            sheetProtected ? '🔓' : '🔒',
            'sheet-protect',
          )}
          {bigBtn(
            t(workbookProtected ? 'appUnprotectWorkbook' : 'appProtectWorkbook'),
            t(workbookProtected === null ? 'appOpenFileFirst' : 'appProtectWorkbookTitle'),
            workbookProtected ? '🔓' : '🔐',
            'workbook-protect',
          )}
          {passwordProtected
            ? bigBtn(
                t('appChangePassword'),
                t('appChangePassword'),
                '🔑',
                'workbook-change-password',
              )
            : null}
          {bigBtn(
            t('appAllowEditRanges'),
            t('appAllowEditRangesTitle'),
            '⬚',
            'allow-edit-ranges-open',
          )}
        </RibbonGroup>
      </div>
    )
  }

  const fontSizes = [9, 10, 11, 12, 14, 16, 18, 22, 26]
  const echoFamily = selectionFormat?.fontFamily ?? 'Aptos'
  const echoSize = selectionFormat?.fontSize ?? 11
  const koFontInfo = lang === 'ko' ? fontInfo : undefined
  const fontGroups = fontFamilyGroups(systemFontFamilies, echoFamily, koFontInfo)
  const familyOption = (family: string, index: number) => ({
    value: family,
    label: fontFamilyLabel(family, koFontInfo),
    sep: index === 0,
  })
  const familyOptions = [
    ...fontGroups.common.map((family) => familyOption(family, -1)),
    ...fontGroups.hangul.map(familyOption),
    ...fontGroups.system.map(familyOption),
  ]
  const sizeOptions = fontSizes.includes(echoSize)
    ? fontSizes
    : [...fontSizes, echoSize].sort((a, b) => a - b)
  return (
    <div className="ribbon" data-ribbon-body="">
      {!WEB_AI_OFF && (
        <RibbonGroup label={aiSubscriptionText(lang, 'aiAssistant')}>
          <button
            className={`ribbon-tool as-button large ai-entry ${aiOpen ? 'active' : ''}`}
            data-tip={t('aiOpenAssistant')}
            onClick={onAiToggle}
          >
            <span className="tool-icon-row">
              <AiMark size={26} />
            </span>
            <span>
              <strong>{aiSubscriptionText(lang, 'aiAssistant')}</strong>
            </span>
          </button>
          {(
            [
              [
                'aiCheckBtn',
                'aiCheckPrompt',
                <>
                  <path d="M11 3.25C15.2802 3.25 18.75 6.71979 18.75 11C18.75 15.2802 15.2802 18.75 11 18.75C6.71979 18.75 3.25 15.2802 3.25 11C3.25 6.71979 6.71979 3.25 11 3.25Z" />
                  <path
                    d="M7.5 10.8235L9.64097 12.9645C9.93755 13.2611 10.4177 13.2634 10.7171 12.9697L14.7647 9"
                    strokeLinecap="round"
                  />
                  <path d="M20 20.5L16.5 17" strokeLinecap="round" />
                </>,
              ],
              [
                'aiAnalyzeBtn',
                'aiAnalyzePrompt',
                <>
                  <path d="M3.88589 14.2073H8.48682" strokeLinecap="round" />
                  <path d="M3.88589 19.0112H8.48682" strokeLinecap="round" />
                  <path d="M3.88589 9.40369H11.692" strokeLinecap="round" />
                  <path d="M3.88589 4.59998H19.1645" strokeLinecap="round" />
                  <path d="M15.1995 10.5445C15.3784 10.0908 16.0206 10.0908 16.1996 10.5445L16.706 11.8286C17.0338 12.6598 17.6918 13.3178 18.523 13.6456L19.8071 14.1521C20.2608 14.331 20.2608 14.9732 19.8071 15.1522L18.523 15.6586C17.6918 15.9864 17.0338 16.6444 16.706 17.4756L16.1996 18.7597C16.0206 19.2134 15.3784 19.2134 15.1995 18.7597L14.693 17.4756C14.3652 16.6444 13.7072 15.9864 12.876 15.6586L11.592 15.1522C11.1382 14.9732 11.1382 14.331 11.592 14.1521L12.876 13.6456C13.7072 13.3178 14.3652 12.6598 14.693 11.8286L15.1995 10.5445Z" />
                </>,
              ],
            ] as const
          ).map(([btnKey, promptKey, paths]) => (
            <button
              key={btnKey}
              className="ribbon-tool as-button large ai-entry"
              disabled={!sheetHasContent}
              data-tip={t(btnKey)}
              onClick={() => onAiRun(t(promptKey))}
            >
              <span className="tool-icon-row">
                <span className="ai-feature-icon" aria-hidden="true">
                  <svg
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.5"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  >
                    {paths}
                  </svg>
                </span>
              </span>
              <span>
                <strong>{t(btnKey)}</strong>
              </span>
            </button>
          ))}
        </RibbonGroup>
      )}
      <RibbonGroup label={t('appGroupClipboard')}>
        <button
          className="ribbon-tool as-button large"
          data-tip={t('appPasteTitle')}
          onClick={() => onCommand('paste')}
        >
          <span className="tool-icon-row">
            <ToolSymbol symbol="📋" />
          </span>
          <span>
            <strong>{t('paste')}</strong>
          </span>
        </button>
        {largeMenu(t('appPasteSpecial'), '📑', t('appPasteSpecialTitle'), [
          { value: 'paste-special:value', label: t('appPasteValuesOnly') },
          { value: 'paste-special:formula', label: t('appPasteFormulasOnly') },
          { value: 'paste-special:format', label: t('appPasteFormattingOnly') },
          { value: 'paste-special:col-width', label: t('appPasteColWidths') },
          { value: 'paste-special:besides-border', label: t('appPasteExceptBorders') },
          { value: PASTE_SPECIAL_OPEN_SHELL_COMMAND, label: t('appCtxPasteSpecial') },
        ])}
        <div className="tool-stack">
          {iconBtn('✂', t('appCutTitle'), 'cut')}
          {iconBtn('⧉', t('appCopyTitle'), 'copy')}
          <button
            data-tip={t('appFormatPainterTip')}
            aria-label={t('appFormatPainter')}
            aria-pressed={formatPainterActive}
            className={formatPainterActive ? 'is-active' : ''}
            onClick={(event) =>
              onCommand(event.detail >= 2 ? 'format-painter:dblclick' : 'format-painter')
            }
          >
            <ToolSymbol symbol="🖌" />
          </button>
        </div>
      </RibbonGroup>
      <RibbonGroup label={t('dlgFcFont')}>
        <div className="ribbon-rows">
          <div className="inline-tools">
            <EditableMenuSelect
              className="select-like font-name"
              label={t('dlgFcFont')}
              data-tip={t('dlgFcFont')}
              value={echoFamily}
              options={familyOptions}
              onOpen={loadSystemFonts}
              matches={(family, query) => matchesFontQuery(query, family, fontInfo)}
              resolve={(text) =>
                familyForTypedName(
                  text,
                  familyOptions.map((option) => option.value),
                  fontInfo,
                )
              }
              onPick={(value) => onCommand(`font-family:${value}`)}
              commit={(text) => onCommand(`font-family:${text}`)}
            />
            <EditableMenuSelect
              className="select-like font-size"
              label={t('appFontSizeTip')}
              data-tip={t('appFontSizeTip')}
              value={String(echoSize)}
              options={sizeOptions.map((size) => ({ value: String(size), label: String(size) }))}
              onPick={(value) => onCommand(`font-size:${value}`)}
              commit={(text) => {
                const size = Number(text.replace(',', '.'))
                if (Number.isFinite(size) && size >= 1 && size <= 409)
                  onCommand(`font-size:${size}`)
              }}
            />
            {iconBtn('A↑', t('appIncreaseFontSize'), 'font-size-step:1', { keepFocus: true })}
            {iconBtn('A↓', t('appDecreaseFontSize'), 'font-size-step:-1', { keepFocus: true })}
          </div>
          <div className="inline-tools">
            {(
              [
                ['bold', 'appBold', selectionFormat?.bold, <b>B</b>],
                ['italic', 'appItalic', selectionFormat?.italic, <em>I</em>],
                ['underline', 'appUnderline', selectionFormat?.underline, <u>U</u>],
                [
                  'underline:double',
                  'appDoubleUnderline',
                  false,
                  <u style={{ textDecorationStyle: 'double' }}>D</u>,
                ],
                ['strike', 'appStrikethrough', selectionFormat?.strike, <s>S</s>],
              ] as const
            ).map(([cmd, tipKey, active, glyph]) => (
              <button
                key={cmd}
                data-tip={t(tipKey)}
                className={active ? 'is-active' : undefined}
                onMouseDown={cmd === 'underline:double' ? undefined : keepCellEditorFocus}
                onClick={() => onCommand(cmd)}
              >
                {glyph}
              </button>
            ))}
            {iconBtn('x²', t('appSuperscript'), 'superscript', {
              active: selectionFormat?.vertAlign === 'superscript',
              keepFocus: true,
            })}
            {iconBtn('x₂', t('appSubscript'), 'subscript', {
              active: selectionFormat?.vertAlign === 'subscript',
              keepFocus: true,
            })}
            <ColorDropdown
              label={t('appFontColor')}
              data-tip={t('appFontColor')}
              split
              display={
                <span className="swatch-letter">
                  A<i style={{ background: fontColor }} />
                </span>
              }
              value={fontColor}
              auto={t('appCalcAuto')}
              onPick={(hex) => {
                setFontColor(hex ?? '#000000')
                onCommand(hex ? `font-color:${hex}` : 'font-color:auto')
              }}
            />
            <ColorDropdown
              label={t('appFillColor')}
              data-tip={t('appFillColor')}
              split
              display={
                <span className="swatch-letter">
                  <ToolSymbol symbol="◧" />
                  <i style={{ background: fillColor }} />
                </span>
              }
              value={fillColor}
              auto={t('dlgFcNoFill')}
              onPick={(hex) => {
                if (hex) setFillColor(hex)
                onCommand(hex ? `fill:${hex}` : 'fill:none')
              }}
            />
            {compactMenu(
              t('appBorders'),
              '⊡',
              t('appBorders'),
              [
                { value: 'all', label: t('appBorderAll'), icon: <BorderAllIcon /> },
                { value: 'outer', label: t('appBorderOuter'), icon: <BorderOuterIcon /> },
                {
                  value: 'thick-outer',
                  label: t('appBorderThickOuter'),
                  icon: <BorderThickOuterIcon />,
                },
                { value: 'top', label: t('appBorderTop'), icon: <BorderTopIcon /> },
                { value: 'bottom', label: t('appBorderBottom'), icon: <BorderBottomIcon /> },
                { value: 'left', label: t('appBorderLeft'), icon: <BorderLeftIcon /> },
                { value: 'right', label: t('appBorderRight'), icon: <BorderRightIcon /> },
                { value: 'none', label: t('appBorderNone'), icon: <BorderNoneIcon /> },
              ],
              (value) => onCommand(`border:${value}:${borderColor}`),
            )}
            <ColorDropdown
              label={t('appBorderColor')}
              data-tip={t('appBorderColor')}
              display={
                <span className="swatch-letter">
                  <ToolSymbol symbol="⊡" />
                  <i style={{ background: borderColor }} />
                </span>
              }
              value={borderColor}
              onPick={(hex) => {
                if (hex) setBorderColor(hex)
              }}
            />
          </div>
        </div>
      </RibbonGroup>
      <RibbonGroup label={t('appGroupAlignment')}>
        <div className="ribbon-rows">
          <div className="inline-tools alignment-tools">
            {iconBtn('⤒', t('appTopAlign'), 'valign:top')}
            {iconBtn('↕', t('appMiddleAlign'), 'valign:middle')}
            {iconBtn('⤓', t('appBottomAlign'), 'valign:bottom')}
            {iconBtn('↩', t('dlgFcWrapText'), 'wrap', { active: selectionFormat?.wrap })}
            {compactMenu(
              t('dlgFcOrientation'),
              '⤴',
              t('dlgFcOrientation'),
              [
                { value: '45', label: t('appAngleCcw') },
                { value: '-45', label: t('appAngleCw') },
                { value: 'vertical', label: t('appVerticalText') },
                { value: '90', label: t('appRotateUp') },
                { value: '-90', label: t('appRotateDown') },
                { value: '0', label: t('appClearRotation') },
              ],
              (value) => onCommand(`rotate:${value}`),
              false,
            )}
          </div>
          <div className="inline-tools alignment-tools">
            {iconBtn('≡', t('appAlignLeft'), 'align:left')}
            {iconBtn('≣', t('appAlignCenter'), 'align:center')}
            {iconBtn('☰', t('appAlignRight'), 'align:right')}
            {iconBtn('⇤', t('appDecreaseIndent'), 'indent-step:-1', {
              disabled: !selectionFormat?.indent,
            })}
            {iconBtn('⇥', t('appIncreaseIndent'), 'indent-step:1', {
              disabled: (selectionFormat?.indent ?? 0) >= 250,
            })}
            {compactMenu(
              t('appMerge'),
              '⇔',
              t('appMergeCells'),
              [
                { value: 'center', label: t('appMergeCenter') },
                { value: 'across', label: t('appMergeAcross') },
                { value: 'cells', label: t('appMergeCells') },
                { value: 'unmerge', label: t('appUnmergeCells') },
              ],
              (value) => onCommand(`merge:${value}`),
            )}
          </div>
        </div>
      </RibbonGroup>
      <RibbonGroup label={t('appGroupNumber')}>
        <div className="ribbon-rows">
          <NumberFormatSelect pattern={selectionFormat?.numberFormat ?? ''} onCommand={onCommand} />
          <div className="inline-tools">
            {(
              [
                [
                  t('appCurrency'),
                  `format:${accountingStyle(ribbonCurrencySymbol(lang))}`,
                  ribbonCurrencySymbol(lang),
                ],
                [t('appPercentTitle'), `format:${PERCENT_STYLE}`, '%'],
                [t('appThousands'), `format:${COMMA_STYLE}`, ','],
                [t('appIncreaseDecimal'), 'decimal-inc', '.0+'],
                [t('appDecreaseDecimal'), 'decimal-dec', '.0−'],
              ] as const
            ).map(([tip, cmd, glyph]) => (
              <button key={cmd} data-tip={tip} aria-label={tip} onClick={() => onCommand(cmd)}>
                {glyph}
              </button>
            ))}
          </div>
        </div>
      </RibbonGroup>
      <RibbonGroup label={t('appGroupStyles')}>
        <div className="styles-stack">
          {rowBtn(t('appConditionalFormatting'), '▤', 'cf-open', t('appConditionalFormatting'), {
            caret: true,
          })}
          {rowMenu(
            t('appFormatAsTable'),
            '▦',
            t('appFormatAsTableTitle'),
            (
              [
                ['TableStyleLight1', 'appTableStyleLight1'],
                ['TableStyleLight9', 'appTableStyleLight9'],
                ['TableStyleMedium2', 'appTableStyleMedium2'],
                ['TableStyleMedium4', 'appTableStyleMedium4'],
                ['TableStyleMedium7', 'appTableStyleMedium7'],
                ['TableStyleDark2', 'appTableStyleDark2'],
              ] as const
            ).map(([value, key]) => ({ value, label: t(key) })),
            (value) => onCommand(`format-as-table:${value}`),
            true,
          )}
          {rowMenu(
            t('appCellStyles'),
            '🎨',
            t('appCellStylesTitle'),
            (
              [
                ['good', 'appStyleGood'],
                ['bad', 'appStyleBad'],
                ['neutral', 'appStyleNeutral'],
                ['input', 'appStyleInput'],
                ['output', 'appStyleOutput'],
                ['calculation', 'appGroupCalculation'],
                ['warning-text', 'appStyleWarningText'],
                ['title', 'appTitle'],
                ['heading-1', 'appStyleHeading1'],
                ['heading-2', 'appStyleHeading2'],
                ['total', 'appStyleTotal'],
                ['accent1-20', 'appStyleAccent120'],
                ['accent1-40', 'appStyleAccent140'],
                ['accent1', 'appStyleAccent1'],
              ] as const
            ).map(([value, key]) => ({ value, label: t(key) })),
            (value) => onCommand(`cell-style:${value}`),
            true,
          )}
        </div>
      </RibbonGroup>
      <RibbonGroup label={t('appGroupCells')}>
        <div className="ribbon-rows">
          <button
            className="styles-row as-button"
            data-tip={t('dlgFcTitle')}
            data-tip-kbd={platformShortcuts('⌘1')}
            onClick={() => onCommand('format-cells')}
          >
            <ToolSymbol symbol="🎨" />
            {t('dlgFcTitle')} {platformShortcuts('⌘1')}
            <CaretIcon />
          </button>
          <div className="inline-tools cell-tools">
            {iconBtn('⤒', t('appInsertRow'), 'insert-row-here')}
            {iconBtn('⤓', t('appDeleteRow'), 'delete-row-here')}
            {iconBtn('⇤', t('appInsertCol'), 'insert-col-here')}
            {iconBtn('⇥', t('appDeleteCol'), 'delete-col-here')}
            {iconBtn('⊞', t('appInsertCells'), 'insert-cells', { kbd: platformShortcuts('⇧⌘=') })}
            {iconBtn('⊟', t('appDeleteCells'), 'delete-cells', { kbd: platformShortcuts('⌘-') })}
            {compactMenu(t('appFormatMenu'), '⇳', t('appFormatMenu'), [
              { value: 'row-height-open', label: `${t('appRowHeight')}…` },
              { value: 'autofit-row-height', label: t('appAutoFitRowHeight') },
              { value: 'col-width-open', label: `${t('appColWidth')}…` },
              { value: 'autofit-col-width', label: t('appAutoFitColWidth') },
            ])}
          </div>
        </div>
      </RibbonGroup>
      <RibbonGroup label={t('appGroupEditing')}>
        <div className="ribbon-rows">
          <div className="inline-tools">
            {compactMenu(t('appAutoSum'), 'Σ', t('appAutoSumTitle'), autoSumOptions(t), (value) =>
              onCommand(`autofn:${value}`),
            )}
            {compactMenu(t('appGroupSortFilter'), '⇅', t('appGroupSortFilter'), [
              { value: 'sort:asc', label: t('appSortAToZ') },
              { value: 'sort:desc', label: t('appSortZToA') },
              { value: 'sort-custom-open', label: t('appCustomSort') },
              { value: 'filter-toggle', label: t('appFilter') },
              { value: 'filter-clear', label: t('appClearFilterTitle') },
              { value: 'filter-reapply', label: t('appReapplyTitle') },
            ])}
            {compactMenu(t('appFillMenu'), '↓', t('appFillMenu'), [
              { value: 'fill-down', label: t('appFillDown') },
              { value: 'fill-right', label: t('appFillRight') },
              { value: 'fill-up', label: t('appFillUp') },
              { value: 'fill-left', label: t('appFillLeft') },
              { value: 'fill-series-open', label: t('appFillSeries') },
              { value: 'flash-fill', label: t('appFlashFill') },
            ])}
            {compactMenu(
              t('clear'),
              '⌫',
              t('clear'),
              [
                { value: 'all', label: t('appClearAll') },
                { value: 'formats', label: t('appClearFormats') },
                { value: 'contents', label: t('appClearContents') },
                { value: 'comments', label: t('appClearComments') },
                { value: 'hyperlinks', label: t('appClearHyperlinks') },
              ],
              (value) => onCommand(`clear-${value}`),
            )}
          </div>
          <div className="inline-tools">
            {(
              [
                [t('appFindTitle'), 'find', '🔍', t('appFind')],
                [t('replace'), 'replace', '⇄', t('replace')],
                [`${t('appGoTo')} ${platformShortcuts('⌘G')}`, 'goto-open', '⌖', t('appGoTo')],
              ] as const
            ).map(([tip, cmd, sym, lbl]) => (
              <button key={cmd} className="labeled" data-tip={tip} onClick={() => onCommand(cmd)}>
                <ToolSymbol symbol={sym} /> {lbl}
              </button>
            ))}
          </div>
        </div>
      </RibbonGroup>
    </div>
  )
}

function autoSumOptions(t: (key: StringKey) => string): { value: string; label: string }[] {
  return [
    { value: 'SUM', label: t('appFnSum') },
    { value: 'AVERAGE', label: t('appFnAverage') },
    { value: 'COUNT', label: t('appFnCountNumbers') },
    { value: 'MAX', label: t('appFnMax') },
    { value: 'MIN', label: t('appFnMin') },
  ]
}

const STAT_LABEL: Record<StatusBarFunc, StringKey> = {
  AVERAGE: 'appFnAverage',
  COUNTA: 'appStatCount',
  COUNT: 'appStatNumericalCount',
  MIN: 'appAxisMin',
  MAX: 'appAxisMax',
  SUM: 'appFnSum',
}

/// Excel's status bar right-click menu: tick the aggregates the footer shows.
function StatusBarStatsMenu({
  at,
  enabled,
  onToggle,
  onClose,
}: {
  readonly at: { x: number; y: number }
  readonly enabled: readonly StatusBarFunc[]
  readonly onToggle: (func: StatusBarFunc) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const ref = useRef<HTMLDivElement>(null)
  useEscapeClose(true, onClose)
  useEffect(() => {
    const onPress = (event: MouseEvent): void => {
      if (!ref.current?.contains(event.target as Node)) onClose()
    }
    window.addEventListener('mousedown', onPress)
    return () => window.removeEventListener('mousedown', onPress)
  }, [onClose])
  // Flip up when the cursor sits near the bottom: the status bar always does.
  const style: React.CSSProperties = {
    left: Math.min(at.x, window.innerWidth - 200),
    bottom: Math.max(8, window.innerHeight - at.y),
  }
  return (
    <div ref={ref} className="status-stats-menu" role="menu" style={style}>
      {STATUS_BAR_FUNCS.map((func) => (
        <button
          key={func}
          type="button"
          role="menuitemcheckbox"
          aria-checked={enabled.includes(func)}
          onClick={() => onToggle(func)}
        >
          <i className="check-box">{enabled.includes(func) ? '✓' : ''}</i>
          {t(STAT_LABEL[func])}
        </button>
      ))}
    </div>
  )
}

/// The quick-access row's customize dropdown: the buttons on the row first,
/// in their Alt+digit order, then the rest of the catalog to tick.
function QuickAccessMenu({
  at,
  ids,
  showDigits,
  builtinTitle,
  onChange,
  onClose,
}: {
  readonly at: { x: number; y: number }
  readonly ids: readonly string[]
  /** Alt+digit exists on Windows and Linux only */
  readonly showDigits: boolean
  readonly builtinTitle: (builtin: QuickAccessBuiltin) => string
  readonly onChange: (next: string[]) => void
  readonly onClose: () => void
}): React.JSX.Element {
  const { t } = useI18n()
  const ref = useRef<HTMLDivElement>(null)
  useEscapeClose(true, onClose)
  useEffect(() => {
    const onPress = (event: MouseEvent): void => {
      const target = event.target as Element
      // the trigger toggles the menu itself
      if (ref.current?.contains(target) || target.closest?.('.qa-customize')) return
      onClose()
    }
    window.addEventListener('mousedown', onPress)
    return () => window.removeEventListener('mousedown', onPress)
  }, [onClose])
  const full = ids.length >= QUICK_ACCESS_MAX_ITEMS
  const label = (id: string): string => {
    const item = quickAccessItem(id)
    if (!item) return id
    return item.builtin ? builtinTitle(item.builtin) : t(item.labelKey)
  }
  const style: React.CSSProperties = {
    left: Math.max(8, Math.min(at.x, window.innerWidth - 300)),
    top: at.y,
    maxHeight: Math.max(160, window.innerHeight - at.y - 12),
  }
  return (
    <div
      ref={ref}
      className="status-stats-menu quick-access-menu"
      role="menu"
      aria-label={t('appQuickAccessCustomize')}
      style={style}
    >
      {showDigits && <p className="quick-access-hint">{t('appQuickAccessHint')}</p>}
      {ids.map((id, index) => (
        <div className="quick-access-row" key={id}>
          <button
            type="button"
            role="menuitemcheckbox"
            aria-checked={true}
            onClick={() => onChange(toggleQuickAccess(ids, id))}
          >
            <i className="check-box">✓</i>
            <span className="quick-access-label">{label(id)}</span>
            {showDigits && <kbd>Alt+{quickAccessDigit(index)}</kbd>}
          </button>
          <button
            type="button"
            className="quick-access-move"
            aria-label={t('appQuickAccessMoveEarlier')}
            data-tip={t('appQuickAccessMoveEarlier')}
            disabled={index === 0}
            onClick={() => onChange(moveQuickAccess(ids, id, -1))}
          >
            <ToolSymbol symbol="↑" />
          </button>
          <button
            type="button"
            className="quick-access-move"
            aria-label={t('appQuickAccessMoveLater')}
            data-tip={t('appQuickAccessMoveLater')}
            disabled={index === ids.length - 1}
            onClick={() => onChange(moveQuickAccess(ids, id, 1))}
          >
            <ToolSymbol symbol="↓" />
          </button>
        </div>
      ))}
      <hr />
      {full && <p className="quick-access-hint">{t('appQuickAccessFull')}</p>}
      {QUICK_ACCESS_CATALOG.filter((item) => !ids.includes(item.id)).map((item) => (
        <button
          key={item.id}
          type="button"
          role="menuitemcheckbox"
          aria-checked={false}
          disabled={full}
          onClick={() => onChange(toggleQuickAccess(ids, item.id))}
        >
          <i className="check-box" />
          <span className="quick-access-label">{label(item.id)}</span>
        </button>
      ))}
      <hr />
      <button
        type="button"
        role="menuitem"
        className="quick-access-reset"
        onClick={() => onChange([...DEFAULT_QUICK_ACCESS])}
      >
        {t('appQuickAccessReset')}
      </button>
    </div>
  )
}

/// Escape-to-close for the ribbon dropdowns; outside-press / blur / shell
/// chrome-press dismissal lives in the shared useDismissablePopover.
function useEscapeClose(open: boolean, close: () => void): void {
  const closeRef = useRef(close)
  closeRef.current = close
  useEffect(() => {
    if (!open) return
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') closeRef.current()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open])
}

/// Custom ribbon dropdown replacing the native <select>: macOS pops the native
/// menu over the control (covering ribbon content), while this panel is
/// anchored below its trigger — same pattern as the slides ribbon's .rb-drop.
function MenuSelect({
  label,
  'data-tip': tip,
  className,
  cover = false,
  display,
  value = '',
  options,
  onPick,
}: {
  /// aria-label (mirrors the old select's aria-label)
  readonly label: string
  readonly 'data-tip'?: string
  /// trigger classes for the combobox look (e.g. 'select-like compact')
  readonly className?: string
  /// invisible trigger stretched over the host tool (old .cover-select)
  readonly cover?: boolean
  /// content shown in the trigger (combobox variants)
  readonly display?: React.ReactNode
  /// currently applied value, highlighted in the open panel ('' = none)
  readonly value?: string
  readonly options: readonly { value: string; label: string; icon?: React.ReactNode }[]
  readonly onPick: (value: string) => void
}): React.JSX.Element {
  const [open, setOpen] = useState(false)
  const wrapRef = useRef<HTMLDivElement>(null)
  // outside press / window blur / shell chrome press — the shared hook
  useDismissablePopover(open, () => setOpen(false), { inside: () => [wrapRef.current] })
  useEscapeClose(open, () => setOpen(false))
  return (
    <div ref={wrapRef} className={`menu-select${cover ? ' menu-select-cover' : ''}`}>
      <button
        type="button"
        className={cover ? 'cover-select' : className}
        data-tip={tip}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        {!cover && (
          <>
            <span className="menu-select-value">{display}</span>
            <CaretIcon />
          </>
        )}
      </button>
      {open && (
        <div className="menu-select-drop" role="listbox" aria-label={label}>
          {options.map((option) => (
            <button
              type="button"
              key={option.value}
              role="option"
              aria-selected={value !== '' && option.value === value}
              className={value !== '' && option.value === value ? 'on' : ''}
              onClick={() => {
                setOpen(false)
                onPick(option.value)
              }}
            >
              {option.icon && <span className="menu-option-icon">{option.icon}</span>}
              {option.label}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

/// Cross-app shared shape gallery (slides parity), minus Lines — the grid
/// renderer draws shapes as filled paths and cannot show stroke-only connectors.
const SHEET_SHAPE_GROUPS = SHAPE_GALLERY_GROUPS.filter(
  (g) => g.groupKey !== 'ribbonShapeGroupLines',
)

/// Shapes dropdown: grouped outline-icon grid (same look/content as docs and
/// slides); the trigger is an invisible cover like MenuSelect's `cover` mode.
function ShapeGallerySelect({
  label,
  onPick,
}: {
  readonly label: string
  readonly onPick: (prst: string) => void
}): React.JSX.Element {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const wrapRef = useRef<HTMLDivElement>(null)
  // outside press / window blur / shell chrome press — the shared hook
  useDismissablePopover(open, () => setOpen(false), { inside: () => [wrapRef.current] })
  useEscapeClose(open, () => setOpen(false))
  return (
    <div ref={wrapRef} className="menu-select menu-select-cover">
      <button
        type="button"
        className="cover-select"
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      />
      {open && (
        <div className="menu-select-drop rb-shape-gallery" role="listbox" aria-label={label}>
          {SHEET_SHAPE_GROUPS.map((group) => (
            <div key={group.groupKey}>
              <div className="rb-drop-title">{t(group.groupKey as StringKey)}</div>
              <div className="rb-shape-grid">
                {group.shapes.map((s) => (
                  <button
                    type="button"
                    key={s.prst}
                    className="rb-shape-cell"
                    data-tip={t(s.labelKey as StringKey)}
                    aria-label={t(s.labelKey as StringKey)}
                    onClick={() => {
                      setOpen(false)
                      onPick(s.prst)
                    }}
                  >
                    <ShapePreview prst={s.prst} size={18} />
                  </button>
                ))}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

/// MenuSelect variant whose trigger is a free-text input (Excel's font
/// name/size boxes): Enter or clicking away commits the typed value, Esc
/// reverts, the caret opens the preset list. With `matches`, typing opens the
/// list narrowed to the options the text matches.
function EditableMenuSelect({
  label,
  'data-tip': tip,
  className,
  value,
  options,
  onOpen,
  matches,
  resolve,
  onPick,
  commit,
}: {
  readonly label: string
  readonly 'data-tip'?: string
  readonly className?: string
  readonly value: string
  readonly options: readonly { value: string; label: string; sep?: boolean }[]
  /// fired on the click that opens the list (lazy option loading)
  readonly onOpen?: () => void
  /// search-as-you-type: does the option answer to the typed text?
  readonly matches?: (value: string, query: string) => boolean
  /// maps typed text to the value it stands for (another name of an option)
  readonly resolve?: (text: string) => string
  readonly onPick: (value: string) => void
  /// apply typed text (caller validates; invalid input is dropped silently)
  readonly commit: (text: string) => void
}): React.JSX.Element {
  const [open, setOpen] = useState(false)
  const [draft, setDraftState] = useState<string | null>(null)
  // mirrors draft synchronously: Enter/Esc call blur(), whose handler runs
  // before the setState above lands
  const draftRef = useRef<string | null>(null)
  const setDraft = (next: string | null): void => {
    draftRef.current = next
    setDraftState(next)
  }
  const wrapRef = useRef<HTMLDivElement>(null)
  // outside press / window blur / shell chrome press — the shared hook
  useDismissablePopover(open, () => setOpen(false), { inside: () => [wrapRef.current] })
  useEscapeClose(open, () => setOpen(false))
  const commitDraft = (): void => {
    const typed = draftRef.current?.trim()
    // the shown value retyped is no change, even when it resolves to another name
    if (typed && typed !== value) {
      const text = resolve ? resolve(typed) : typed
      if (text !== value) commit(text)
    }
    setDraft(null)
  }
  const shown =
    matches && draft !== null ? options.filter((option) => matches(option.value, draft)) : options
  return (
    <div ref={wrapRef} className="menu-select">
      <span className={`${className ?? ''} menu-select-edit`} data-tip={tip}>
        <input
          value={draft ?? value}
          aria-label={label}
          onFocus={(event) => event.currentTarget.select()}
          onChange={(event) => {
            setDraft(event.currentTarget.value)
            if (matches && !open) {
              onOpen?.()
              setOpen(true)
            }
          }}
          onKeyDown={(event) => {
            // Enter while an IME composition is open only confirms the composition
            if (event.nativeEvent.isComposing) return
            if (event.key === 'Enter') {
              if (matches) setOpen(false)
              // a search that names no option outright applies its first result
              const typed = draftRef.current?.trim()
              const first = matches && typed ? shown[0] : undefined
              if (first && !options.some((option) => option.value === typed)) {
                setDraft(null)
                event.currentTarget.blur()
                if (first.value !== value) onPick(first.value)
                return
              }
              event.currentTarget.blur() // blur handler commits
            } else if (event.key === 'Escape') {
              setDraft(null)
              event.currentTarget.blur()
            }
          }}
          onBlur={(event) => {
            // focus moved into the dropdown → let the option click win
            if (wrapRef.current?.contains(event.relatedTarget as Node)) return
            commitDraft()
          }}
        />
        <button
          type="button"
          className="menu-select-caret"
          aria-label={label}
          aria-haspopup="listbox"
          aria-expanded={open}
          onClick={() => {
            if (!open) onOpen?.()
            setOpen(!open)
          }}
        >
          <CaretIcon />
        </button>
      </span>
      {open && shown.length > 0 && (
        <div className="menu-select-drop" role="listbox" aria-label={label}>
          {shown.map((option, index) => (
            <button
              type="button"
              key={option.value}
              role="option"
              aria-selected={option.value === value}
              // no rule above the first row: a narrowed list can start at a group's first option
              className={`${option.value === value ? 'on' : ''}${option.sep && index > 0 ? ' sep-above' : ''}`}
              onClick={() => {
                setOpen(false)
                setDraft(null)
                onPick(option.value)
              }}
            >
              {option.label}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

function NumberFormatSelect({
  pattern,
  onCommand,
}: {
  readonly pattern: string
  readonly onCommand: (command: string) => void
}): React.JSX.Element {
  const { t } = useI18n()
  const current = categoryOptionForPattern(pattern)
  const localized = (label: string): string => {
    const labelKey = NUMBER_FORMAT_LABEL[label]
    return labelKey ? t(labelKey) : label
  }
  return (
    <MenuSelect
      className="select-like"
      label={t('appCtxNumberFormat')}
      data-tip={pattern || t('dlgFcNumGeneral')}
      value={current}
      display={localized(current)}
      options={numberFormatCategories().map((category) => ({
        value: category.label,
        label: localized(category.label),
      }))}
      onPick={(value) => {
        const category = numberFormatCategories().find((candidate) => candidate.label === value)
        if (category) onCommand(`format:${category.pattern}`)
      }}
    />
  )
}

function RibbonGroup({
  label,
  children,
}: {
  readonly label: string
  readonly children: React.ReactNode
}): React.JSX.Element {
  // No visible group captions — the label stays for assistive tech.
  return (
    <section className="ribbon-group" aria-label={label}>
      <div className="ribbon-group-content">{children}</div>
    </section>
  )
}

function RibbonButton({
  label,
  detail,
  symbol,
  accent = false,
  menu = false,
  compact = false,
  large = false,
  active = false,
  disabled = false,
  onClick,
}: {
  readonly label: string
  readonly detail: string
  readonly symbol: string
  readonly accent?: boolean
  readonly menu?: boolean
  /** Icon-only in narrow windows (e.g. Cut/Copy). */
  readonly compact?: boolean
  /** Icon over label, for the tall Insert-tab buttons. */
  readonly large?: boolean
  /** Pressed-state echo (e.g. highlighting the current chart type). */
  readonly active?: boolean
  readonly disabled?: boolean
  readonly onClick: () => void
}): React.JSX.Element {
  return (
    <button
      className={`ribbon-tool as-button ${accent ? 'accent' : ''} ${compact ? 'compact-icon' : ''} ${large ? 'large' : ''} ${active ? 'active' : ''}`}
      onClick={onClick}
      disabled={disabled}
      data-tip={label}
      data-tip-detail={detail}
    >
      {large ? (
        // The dropdown caret sits beside the icon (top row, inside the
        // hover plate), not after the label
        <span className="tool-icon-row">
          <ToolSymbol symbol={symbol} />
          {menu && <CaretIcon />}
        </span>
      ) : (
        <ToolSymbol symbol={symbol} />
      )}
      <span>
        <strong>
          {label}
          {!large && menu && <CaretIcon />}
        </strong>
        <small>{detail}</small>
      </span>
    </button>
  )
}

function fillSeriesDefaultType(numberFormat: string | undefined): FillSeriesType {
  return numberFormat && numberFormatLabel(numberFormat) === 'Date' ? 'date' : 'linear'
}

/// The host a query reads from, shown next to its name so the reader can see
/// where a refresh would go before they ask for one.
function queryConnectionHost(source: string): string {
  try {
    return new URL(source).host
  } catch {
    return source
  }
}

/**
 * Copies `text` on a press. An embedding page that does not delegate `clipboard-write` to the
 * iframe makes the async clipboard refuse even then; a selected textarea and the copy command
 * need only the press. The label says when neither worked, and the text stays selectable.
 */
function CopyButton({ text }: { readonly text: string }): React.JSX.Element {
  const { t } = useI18n()
  const [state, setState] = useState<'idle' | 'copied' | 'failed'>('idle')
  const copyBySelection = (): boolean => {
    const area = document.createElement('textarea')
    area.value = text
    area.style.cssText = 'position:fixed;opacity:0'
    document.body.append(area)
    area.select()
    try {
      return document.execCommand('copy')
    } catch {
      return false
    } finally {
      area.remove()
    }
  }
  const copy = (): void => {
    // undefined on a page that is not a secure context (plain http)
    const written = navigator.clipboard?.writeText(text)
    // the press's activation outlasts the refusal, so the copy command still counts as the person's
    const copied = written
      ? written.then(
          () => true,
          () => copyBySelection(),
        )
      : Promise.resolve(copyBySelection())
    void copied.then((done) => setState(done ? 'copied' : 'failed'))
  }
  return (
    <button type="button" onClick={copy}>
      {t(state === 'copied' ? 'appCopied' : state === 'failed' ? 'appCopyFailed' : 'copy')}
    </button>
  )
}
