use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, Write};
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Waker};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zip::ZipArchive;

pub mod archive;
pub mod convert;
pub mod find;
pub mod protocol;
pub mod recalc;
mod rels_normalize;
mod richdata;
mod shared_formulas;
pub use shared_formulas::translate_shared_formula;
pub mod spreadsheetml;
pub mod stream_patch;
mod visuals;

mod cell_images;
mod escher;
pub mod external_links;
mod odf_cell_styles;
mod odf_chart_parts;
mod odf_drawing_parts;
mod odf_drawings;
mod odf_formula;
mod odf_functions;
#[cfg(test)]
mod odf_import_tests;
mod odf_layout;
mod odf_number_format;
mod odf_page;
mod odf_pivots;
mod odf_rules;
mod odf_sheet_format;
mod odf_sheet_parts;
mod ods_chart;
mod ods_drawing;
pub mod ods_export;
mod ods_pivot;
mod ods_print;
mod ods_rules;
mod ods_styles;
mod refs;
mod sparklines;
mod table_styles;
#[cfg(test)]
mod tests;
mod types;
mod workbook;
mod worksheet;
mod xls_biff;
mod xls_print;
mod xls_styles;
mod xlsx_package;
mod xml_util;

use cell_images::*;
use refs::*;
use sparklines::*;
use table_styles::*;
pub use types::*;
use workbook::*;
use worksheet::*;
use xml_util::*;

pub use visuals::{CellStyle, MediaResult, ThemeFonts, VisualObject};
use visuals::{ColorContext, SheetVisualSource, SourceFormats};

const CHUNK_ROW_COUNT: usize = 256;
const MAX_RANGE_CELLS: usize = 100_000;
const RANGE_WAIT: Duration = Duration::from_millis(750);
/// Reads this far past the indexed row would only burn the full RANGE_WAIT;
/// answer immediately instead and let the caller poll.
const RANGE_WAIT_MAX_LAG_ROWS: usize = 16 * CHUNK_ROW_COUNT;
const MAX_FORMULA_CELLS: usize = 100_000;

#[derive(Debug, Default, Deserialize, Serialize)]
struct ChunkData {
    cells: Vec<CellRecord>,
    rows: Vec<RowProperty>,
}

#[derive(Debug)]
pub enum SidecarError {
    InvalidRequest(String),
    Io(String),
    Workbook(String),
    /// The formula engine declines this workbook for good (a 1904 date
    /// system, a model it cannot import, one too large to evaluate): unlike a
    /// failed run, another try gives the same answer, so a host stops asking.
    Refused(String),
    /// A cancel that landed after the request was already executing. Kept
    /// apart from a failure so the host can tell an abandoned open from a
    /// workbook it could not read.
    Cancelled,
}

impl std::fmt::Display for SidecarError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRequest(message)
            | Self::Io(message)
            | Self::Workbook(message)
            | Self::Refused(message) => formatter.write_str(message),
            Self::Cancelled => formatter.write_str("Request was cancelled by the client."),
        }
    }
}

impl SidecarError {
    /// The cooperative abort an in-flight request reports.
    pub fn cancelled() -> Self {
        Self::Cancelled
    }
}

impl std::error::Error for SidecarError {}

impl From<std::io::Error> for SidecarError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<zip::result::ZipError> for SidecarError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Workbook(error.to_string())
    }
}

impl From<quick_xml::Error> for SidecarError {
    fn from(error: quick_xml::Error) -> Self {
        Self::Workbook(error.to_string())
    }
}

impl From<serde_json::Error> for SidecarError {
    fn from(error: serde_json::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// Owns an open's cache directory from the moment it is created until the
/// open commits it to a session. Drop-based so every exit after creation — a
/// cooperative cancel, a failed read, a panic — reclaims the directory; only
/// `commit` lets it outlive the open, and a committed one is removed by
/// `WorkbookSession::close`.
#[derive(Debug)]
struct CacheDirectory {
    path: PathBuf,
    committed: bool,
}

impl CacheDirectory {
    fn create(path: PathBuf) -> Result<Self, SidecarError> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&path)?;
        Ok(Self {
            path,
            committed: false,
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// Hands the directory over to a session; only now may it outlive the open.
    fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for CacheDirectory {
    fn drop(&mut self) {
        if !self.committed && self.path.exists() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Whether this build can run work on background threads. WebAssembly
/// without threads (wasm32-wasip1, a browser without cross-origin isolation)
/// and the `single-thread` feature run the same work inline: a sheet is
/// indexed completely the first time it is read, and a recalc answers before
/// the next request is read.
pub const THREADS: bool = !cfg!(any(
    feature = "single-thread",
    all(target_family = "wasm", not(target_feature = "atomics"))
));

/// `std::env::temp_dir` panics on WASI, which has no notion of one: there the
/// host maps a directory and names it in `TMPDIR` (`/tmp` when unset).
fn temp_dir() -> PathBuf {
    if cfg!(target_os = "wasi") {
        std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
    } else {
        std::env::temp_dir()
    }
}

/// Creates the cache directory an open needs. This is the one boundary where
/// the open touches the filesystem, so it is the one abort that happens after
/// the directory exists: returning here drops the guard, which reclaims it,
/// making the cancel path as clean as the success path.
fn create_cache_directory(
    session_id: &str,
    cancelled: &AtomicBool,
) -> Result<CacheDirectory, SidecarError> {
    let path = temp_dir().join(format!("ai-excel-session-{session_id}"));
    let directory = CacheDirectory::create(path)?;
    if cancelled.load(Ordering::Acquire) {
        return Err(SidecarError::cancelled());
    }
    Ok(directory)
}

pub struct WorkbookSessions {
    sessions: HashMap<String, WorkbookSession>,
    /// The session and sheet `read_range` read last: `index_step` carries
    /// its walk first, the sheet the person is looking at.
    last_read: Option<(String, usize)>,
    /// Counts `index_step` calls: the sheet the others take turns from
    index_turn: usize,
}

/// Excel wraps password-encrypted workbooks in an OLE2 compound container
/// rather than a ZIP package. Detect that signature before the zip reader
/// runs so the open fails with an explanation instead of "invalid Zip
/// archive: Could not find EOCD" (genoffice#2076). The file cursor is rewound so the
/// caller can keep reading from the start.
fn is_ole2_container(file: &mut File) -> std::io::Result<bool> {
    const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    let mut magic = [0u8; 8];
    let read = file.read(&mut magic)?;
    file.rewind()?;
    Ok(read == OLE2_MAGIC.len() && magic == OLE2_MAGIC)
}

/// `Path::canonicalize`, which WASI does not support: there the host hands over absolute
/// paths in a sandbox without symlinks or a working directory, so the path is already
/// canonical and only has to exist.
pub(crate) fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    if cfg!(target_os = "wasi") {
        fs::metadata(path)?;
        Ok(path.to_path_buf())
    } else {
        path.canonicalize()
    }
}

impl WorkbookSessions {
    pub fn new() -> Self {
        Self {
            sessions: HashMap::new(),
            last_read: None,
            index_turn: 0,
        }
    }

    #[cfg(test)]
    /// Sessions currently registered. A cancelled open must leave none, or a
    /// later read-range would hit a session the host never opened.
    fn session_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn open(&mut self, path: &Path) -> Result<WorkbookMetadata, SidecarError> {
        self.open_with_locale(path, "zh", None, &AtomicBool::new(false))
    }

    /// Opens a workbook, polling `cancelled` at stage boundaries so a cancel
    /// that lands once the host has already dequeued this request still
    /// abandons the open instead of running it to completion for a result
    /// nobody will read. A cancel arriving past the last boundary lets the
    /// open finish, as before.
    pub fn open_with_locale(
        &mut self,
        path: &Path,
        locale: &str,
        short_date_format: Option<&str>,
        cancelled: &AtomicBool,
    ) -> Result<WorkbookMetadata, SidecarError> {
        // Before any work: the host may have cancelled before this ran at all.
        if cancelled.load(Ordering::Acquire) {
            return Err(SidecarError::cancelled());
        }
        let canonical_path = canonicalize(path)?;
        let mut file = File::open(&canonical_path)?;
        if is_ole2_container(&mut file)? {
            return Err(SidecarError::Workbook(
                "This workbook is password-protected and must be decrypted by the host application.".into(),
            ));
        }
        let mut archive = ZipArchive::new(file)?;
        let workbook_path = canonical_path.clone();
        archive::validate_entries(&mut archive)?;
        // The archive is open and validated and nothing has been written to
        // disk yet, so abandoning here costs only the parse already done.
        if cancelled.load(Ordering::Acquire) {
            return Err(SidecarError::cancelled());
        }
        let entry_count = archive.len();
        let mut color_context = visuals::read_theme_palette(&mut archive)?;
        visuals::read_indexed_palette(&mut archive, &mut color_context)?;
        let theme_colors = color_context.palette_hex();
        let theme_fonts = visuals::read_theme_fonts(&mut archive)?;
        let shared_strings = Arc::new(read_shared_strings(&mut archive, &color_context)?);
        let (declarations, workbook_protection, active_tab, date_1904) =
            read_sheet_declarations(&mut archive)?;
        let relationships = read_workbook_relationships(&mut archive)?;
        let (styles, dxf_styles, normal_font_name) = visuals::read_styles(
            &mut archive,
            &color_context,
            theme_fonts.as_ref(),
            locale,
            short_date_format,
        )?;
        let custom_table_styles = read_custom_table_styles(&mut archive, &dxf_styles);
        let rich_value_images = richdata::read_rich_value_images(&mut archive);
        let wps_cell_images = read_wps_cell_images(&mut archive);
        let mut cell_image_count = 0usize;
        let mut note_image_count = 0usize;
        let mut sheets = Vec::with_capacity(declarations.len());
        let mut runtimes = Vec::with_capacity(declarations.len());
        let mut visual_sources = Vec::with_capacity(declarations.len());
        let mut sheet_names = Vec::with_capacity(declarations.len());
        let mut stored_cell_budget = STORED_CELL_COUNT_BUDGET;

        for declaration in declarations {
            // One poll per worksheet rather than between reads: a
            // many-sheet workbook spends most of its open in this loop, and
            // a poll per statement would cost more than it saves.
            if cancelled.load(Ordering::Acquire) {
                return Err(SidecarError::cancelled());
            }
            let target = relationships
                .get(&declaration.relationship_id)
                .ok_or_else(|| {
                    SidecarError::Workbook(format!(
                        "Missing worksheet relationship {}.",
                        declaration.relationship_id
                    ))
                })?;
            let worksheet_path = normalize_worksheet_path(target)?;
            let source_xml_bytes = zip_entry(&mut archive, &worksheet_path)?.size();
            let dimensions = read_sheet_dimensions(
                &mut archive,
                &worksheet_path,
                &color_context,
                &mut stored_cell_budget,
            )?;
            let tables = read_sheet_tables(
                &mut archive,
                &worksheet_path,
                &color_context,
                &custom_table_styles,
            )?;
            let comments = visuals::read_comments(&mut archive, &worksheet_path)?
                .into_iter()
                .filter_map(|comment| {
                    let anchor = comment
                        .reference
                        .split(':')
                        .next()
                        .unwrap_or(&comment.reference);
                    let (row, column) = parse_address(&anchor.replace('$', "")).ok()?;
                    let image = comment.image_media_path.map(|media_path| {
                        note_image_count += 1;
                        CommentImageInfo {
                            id: format!("note-picture-{note_image_count}"),
                            media_path,
                        }
                    });
                    Some(CommentInfo {
                        row,
                        column,
                        author: comment.author,
                        text: comment.text,
                        thread: comment.thread,
                        image,
                    })
                })
                .collect();
            let sparklines = parse_sparkline_groups(&mut Reader::from_reader(
                dimensions.without_cells.as_bytes(),
            ))?;
            let cell_images = read_sheet_cell_images(
                &mut archive,
                &worksheet_path,
                &rich_value_images,
                &wps_cell_images,
                &mut cell_image_count,
            )?;
            let (pivot_infos, pivots_without_ref) =
                visuals::read_pivot_tables(&mut archive, &worksheet_path)?;
            let pivot_ranges: Vec<_> = pivot_infos
                .iter()
                .filter_map(|info| parse_range_reference(&info.output_ref))
                .collect();
            let pivots_unlocated = pivots_without_ref + pivot_infos.len() - pivot_ranges.len();
            let pivot_tables = pivot_infos
                .into_iter()
                .map(|info| {
                    let mut palette =
                        pivot_style_palette(info.style_name.as_deref(), &color_context);
                    if !info.show_row_stripes {
                        palette.stripe_fill = None;
                        palette.second_row_stripe_fill = None;
                    }
                    if !info.show_col_stripes {
                        palette.column_stripe_fill = None;
                        palette.second_column_stripe_fill = None;
                    }
                    PivotTableInfo {
                        palette,
                        styled: info
                            .style_name
                            .as_deref()
                            .is_some_and(|name| !name.is_empty()),
                        path: info.path,
                        cache_path: info.cache_path,
                        output_ref: info.output_ref,
                        first_data_row: info.first_data_row,
                        first_data_col: info.first_data_col,
                        row_grand_totals: info.row_grand_totals,
                        row_kinds: info.row_kinds,
                    }
                })
                .collect();
            let structure_locked = visuals::anchored_part_too_large(
                &mut archive,
                &worksheet_path,
                &dimensions.without_cells,
            )?;
            let id = format!("sheet-{}", declaration.sheet_id);
            // A table may extend past the last written cell (a header-only
            // sheet whose table spans empty data rows); its banding and
            // frame still render there, so the grid must reach it.
            let (mut row_count, mut column_count) = (dimensions.row_count, dimensions.column_count);
            for table in &tables {
                row_count = row_count.max(table.range.end_row + 1);
                column_count = column_count.max(table.range.end_column + 1);
            }
            sheet_names.push((declaration.name.clone(), worksheet_path.clone()));
            sheets.push(SheetMetadata {
                id: id.clone(),
                name: declaration.name,
                row_count,
                column_count,
                source_xml_bytes,
                stored_cell_count: dimensions.stored_cell_count,
                value_cell_count: dimensions.value_cell_count,
                value_row_count: dimensions.value_extent.map(|(rows, _)| rows),
                value_column_count: dimensions.value_extent.map(|(_, columns)| columns),
                column_widths: dimensions.column_widths,
                default_row_height: dimensions.default_row_height,
                default_row_height_fixed: dimensions.default_row_height_fixed,
                default_column_width: dimensions.default_column_width,
                base_column_width: dimensions.base_column_width,
                freeze: dimensions.freeze,
                hidden: declaration.hidden,
                very_hidden: declaration.very_hidden,
                structure_locked,
                tab_color: dimensions.tab_color,
                show_grid_lines: dimensions.show_grid_lines,
                show_formulas: dimensions.show_formulas,
                show_row_col_headers: dimensions.show_row_col_headers,
                right_to_left: dimensions.right_to_left,
                zoom_scale: dimensions.zoom_scale,
                outline_level_row: dimensions.outline_level_row,
                outline_level_col: dimensions.outline_level_col,
                outline_summary_below: dimensions.outline_summary_below,
                outline_summary_right: dimensions.outline_summary_right,
                tables,
                comments,
                pivot_ranges,
                pivots_unlocated,
                pivot_tables,
                sparklines,
                print_area: None,
                print_titles: None,
                has_scoped_defined_names: false,
                cell_images,
            });
            visual_sources.push(SheetVisualSource {
                sheet_id: id,
                worksheet_path: worksheet_path.clone(),
                without_cells: dimensions.without_cells,
            });
            runtimes.push(SheetRuntime::new(worksheet_path));
        }
        if sheets.is_empty() {
            return Err(SidecarError::Workbook(
                "Workbook contains no readable worksheets.".into(),
            ));
        }
        // Value-less cells are kept when their xf paints something visible
        // (fill/border) or differs from the default xf in number format,
        // font or alignment — formatting a user's future input inherits (#169).
        let default_style = styles.first().cloned().unwrap_or_default();
        let styled_xfs: Arc<Vec<bool>> = Arc::new(
            styles
                .iter()
                .map(|style| style.styles_blank_cell(&default_style))
                .collect(),
        );
        let mut source_formats = SourceFormats::new(sheet_names, &styles);
        let visual_objects = visuals::read_visual_objects(
            &mut archive,
            &visual_sources,
            &color_context,
            &mut source_formats,
        )?;
        let (defined_names, print_names, scoped_sheets) = read_defined_names(&mut archive)?;
        for (sheet_index, sheet) in sheets.iter_mut().enumerate() {
            if let Some(names) = print_names.get(&sheet_index) {
                sheet.print_area = names.area.clone();
                sheet.print_titles = names.titles.clone();
            }
            sheet.has_scoped_defined_names = scoped_sheets.contains(&sheet_index);
        }

        // Last boundary before the open touches the filesystem; past here the
        // only way to stop it is create_cache_directory's own poll.
        if cancelled.load(Ordering::Acquire) {
            return Err(SidecarError::cancelled());
        }
        let session_id = Uuid::new_v4().to_string();
        let mut cache_directory = create_cache_directory(&session_id, cancelled)?;
        let name = canonical_path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("workbook.xlsx")
            .to_owned();
        self.sessions.insert(
            session_id.clone(),
            WorkbookSession {
                path: workbook_path,
                sheets: sheets.clone(),
                runtimes,
                shared_strings,
                styled_xfs,
                color_context: Arc::new(color_context),
                visuals: visual_objects.clone(),
                cache_directory: cache_directory.path().to_path_buf(),
                cancelled: Arc::new(AtomicBool::new(false)),
            },
        );
        // The session now owns the directory; Close reclaims it. Committing
        // only after the insert keeps the two in lockstep, so a directory
        // that survives the open always has a session behind it.
        cache_directory.commit();
        Ok(WorkbookMetadata {
            session_id,
            name,
            entry_count,
            sheets,
            active_tab,
            styles,
            dxf_styles,
            visuals: visual_objects,
            defined_names,
            theme_colors,
            theme_fonts,
            normal_font_name,
            workbook_protection,
            date1904: date_1904,
            short_date_format: short_date_format.map(ToOwned::to_owned),
        })
    }

    pub fn read_range(
        &mut self,
        session_id: &str,
        sheet_id: &str,
        range: &CellRange,
    ) -> Result<RangeResult, SidecarError> {
        let session = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown workbook session.".into()))?;
        let sheet_index = session
            .sheets
            .iter()
            .position(|sheet| sheet.id == sheet_id)
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown worksheet.".into()))?;
        range.validate(&session.sheets[sheet_index])?;
        session.start_parser(sheet_index, THREADS)?;
        session.advance_index_for(sheet_index, range);
        let result = session.read_range(sheet_index, range);
        self.last_read = Some((session_id.to_owned(), sheet_index));
        result
    }

    /// Carries the walks `read_range` left partway on by up to `chunks`
    /// chunks in all, the walk of the sheet read last first, then the others
    /// in turn (each call starts one sheet further on); whether any walk is
    /// still unfinished. A build with threads keeps no such walks: it answers
    /// false at once.
    pub fn index_step(&mut self, chunks: usize) -> bool {
        let mut context = Context::from_waker(Waker::noop());
        let mut budget = chunks;
        let mut step = |runtime: &mut SheetRuntime| {
            while budget > 0
                && let Some(running) = runtime.walk.as_mut()
            {
                budget -= 1;
                if running.as_mut().poll(&mut context).is_ready() {
                    runtime.walk = None;
                }
            }
        };
        if let Some((session_id, sheet_index)) = &self.last_read
            && let Some(runtime) = self
                .sessions
                .get_mut(session_id)
                .and_then(|session| session.runtimes.get_mut(*sheet_index))
        {
            step(runtime);
        }
        let turn = self.index_turn;
        self.index_turn = self.index_turn.wrapping_add(1);
        for session in self.sessions.values_mut() {
            let count = session.runtimes.len();
            for offset in 0..count {
                step(&mut session.runtimes[(turn + offset) % count]);
            }
        }
        self.sessions.values().any(|session| {
            session
                .runtimes
                .iter()
                .any(|runtime| runtime.walk.is_some())
        })
    }

    pub fn read_formula_cells(
        &mut self,
        session_id: &str,
        sheet_id: &str,
    ) -> Result<FormulaCellsResult, SidecarError> {
        let session = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown workbook session.".into()))?;
        let sheet_index = session
            .sheets
            .iter()
            .position(|sheet| sheet.id == sheet_id)
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown worksheet.".into()))?;
        session.ensure_parser(sheet_index)?;
        session.read_formula_cells(sheet_index)
    }

    pub fn read_row_outline(
        &mut self,
        session_id: &str,
        sheet_id: &str,
    ) -> Result<RowOutlineResult, SidecarError> {
        let session = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown workbook session.".into()))?;
        let sheet_index = session
            .sheets
            .iter()
            .position(|sheet| sheet.id == sheet_id)
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown worksheet.".into()))?;
        session.ensure_parser(sheet_index)?;
        session.read_row_outline(sheet_index)
    }

    pub fn close(&mut self, session_id: &str) -> Result<(), SidecarError> {
        let session = self
            .sessions
            .remove(session_id)
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown workbook session.".into()))?;
        session.close()
    }

    /// The workbook file behind a session, for cross-subsystem cleanup
    /// (the recalc cache keys resident models by path).
    pub fn session_path(&self, session_id: &str) -> Option<PathBuf> {
        self.sessions
            .get(session_id)
            .map(|session| session.path.clone())
    }

    pub fn read_media(
        &self,
        session_id: &str,
        visual_id: &str,
    ) -> Result<MediaResult, SidecarError> {
        let session = self
            .sessions
            .get(session_id)
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown workbook session.".into()))?;
        let media_path = session
            .visuals
            .iter()
            .find(|visual| visual.id == visual_id)
            .and_then(|visual| {
                visual
                    .media_path
                    .as_deref()
                    .or(visual.fill_media_path.as_deref())
            })
            .or_else(|| {
                session
                    .sheets
                    .iter()
                    .flat_map(|sheet| sheet.cell_images.iter())
                    .find(|image| image.id == visual_id)
                    .map(|image| image.media_path.as_str())
            })
            .or_else(|| {
                // A picture inside a note is reachable the same way, under the
                // id its comment carries.
                session
                    .sheets
                    .iter()
                    .flat_map(|sheet| sheet.comments.iter())
                    .find_map(|comment| {
                        comment
                            .image
                            .as_ref()
                            .filter(|image| image.id == visual_id)
                            .map(|image| image.media_path.as_str())
                    })
            })
            .map(str::to_owned)
            .or_else(|| session.header_footer_picture_path(visual_id))
            .ok_or_else(|| SidecarError::InvalidRequest("Unknown workbook image.".into()))?;
        let file = File::open(&session.path)?;
        let mut archive = ZipArchive::new(file)?;
        visuals::read_media(&mut archive, &media_path)
    }
}

impl Default for WorkbookSessions {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WorkbookSessions {
    fn drop(&mut self) {
        for (_, session) in self.sessions.drain() {
            let _ = session.close();
        }
    }
}

struct WorkbookSession {
    path: PathBuf,
    sheets: Vec<SheetMetadata>,
    runtimes: Vec<SheetRuntime>,
    shared_strings: Arc<Vec<SharedString>>,
    styled_xfs: Arc<Vec<bool>>,
    color_context: Arc<ColorContext>,
    visuals: Vec<VisualObject>,
    cache_directory: PathBuf,
    cancelled: Arc<AtomicBool>,
}

impl WorkbookSession {
    /// Media path behind a header/footer picture id (`&G` slots live on the
    /// indexed sheet state, so only completed sheets can resolve one).
    fn header_footer_picture_path(&self, picture_id: &str) -> Option<String> {
        self.runtimes.iter().find_map(|runtime| {
            let (lock, _) = &*runtime.state;
            let index = lock.lock().ok()?;
            index
                .page_setup
                .as_ref()?
                .header_footer_pictures
                .iter()
                .find(|picture| picture.id == picture_id)
                .map(|picture| picture.media_path.clone())
        })
    }

    /// Starts the sheet's walk if it has not started and, without threads,
    /// runs it to the end: what every reader but `read_range` expects.
    fn ensure_parser(&mut self, sheet_index: usize) -> Result<(), SidecarError> {
        self.start_parser(sheet_index, THREADS)?;
        self.advance_index(sheet_index, None);
        Ok(())
    }

    /// Starts the sheet's walk once: on a thread of its own when `threaded`,
    /// else kept here for `advance_index` and `index_step` to carry on.
    fn start_parser(&mut self, sheet_index: usize, threaded: bool) -> Result<(), SidecarError> {
        let runtime = &mut self.runtimes[sheet_index];
        if runtime.started {
            return Ok(());
        }
        let path = self.path.clone();
        let worksheet_path = runtime.worksheet_path.clone();
        let cache_directory = self.cache_directory.clone();
        let state = Arc::clone(&runtime.state);
        let shared_strings = Arc::clone(&self.shared_strings);
        let styled_xfs = Arc::clone(&self.styled_xfs);
        let color_context = Arc::clone(&self.color_context);
        // The capped overlay list is the single source of truth: only cells
        // that actually got a picture record lose their cached error.
        let rich_image_cells: Arc<HashSet<(usize, usize)>> = Arc::new(
            self.sheets[sheet_index]
                .cell_images
                .iter()
                .map(|image| (image.row, image.column))
                .collect(),
        );
        let cancelled = Arc::clone(&self.cancelled);
        // A closure, so a thread builds the walk where it runs it
        let walk = move || async move {
            let result = index_worksheet(
                &path,
                &worksheet_path,
                sheet_index,
                &cache_directory,
                &shared_strings,
                &styled_xfs,
                &color_context,
                &rich_image_cells,
                &state,
                &cancelled,
            )
            .await;
            let (lock, condition) = &*state;
            if let Ok(mut index) = lock.lock() {
                match result {
                    Ok(()) => index.complete = true,
                    Err(error) => index.error = Some(error.to_string()),
                }
                condition.notify_all();
            }
        };
        if threaded {
            runtime.handle = Some(
                thread::Builder::new()
                    .name(format!("xlsx-index-{sheet_index}"))
                    .spawn(move || run_to_end(walk()))?,
            );
        } else {
            runtime.walk = Some(Box::pin(walk()));
        }
        runtime.started = true;
        Ok(())
    }

    /// Carries a walk kept by `start_parser` on until it has indexed
    /// `through_row`, or to its end when None. A walk on a thread needs nothing.
    fn advance_index(&mut self, sheet_index: usize, through_row: Option<usize>) {
        let SheetRuntime { walk, state, .. } = &mut self.runtimes[sheet_index];
        let Some(running) = walk.as_mut() else {
            return;
        };
        let mut context = Context::from_waker(Waker::noop());
        loop {
            if let Some(row) = through_row {
                let reached = state.0.lock().map_or(true, |index| {
                    index.complete
                        || index.error.is_some()
                        || index
                            .indexed_through_row
                            .is_some_and(|indexed| indexed >= row)
                });
                if reached {
                    return;
                }
            }
            if running.as_mut().poll(&mut context).is_ready() {
                *walk = None;
                return;
            }
        }
    }

    /// Without threads, the walk runs here as far as the range needs and no
    /// further; a range far past it answers with what is indexed, as the
    /// threaded build does, while `index_step` carries the walk on.
    fn advance_index_for(&mut self, sheet_index: usize, range: &CellRange) {
        let far_ahead = self.runtimes[sheet_index]
            .state
            .0
            .lock()
            .is_ok_and(|index| {
                index
                    .indexed_through_row
                    .map_or(range.start_row, |row| range.start_row.saturating_sub(row))
                    >= RANGE_WAIT_MAX_LAG_ROWS
            });
        if !far_ahead {
            self.advance_index(sheet_index, Some(range.end_row));
        }
    }

    fn read_range(
        &self,
        sheet_index: usize,
        range: &CellRange,
    ) -> Result<RangeResult, SidecarError> {
        let runtime = &self.runtimes[sheet_index];
        let (lock, condition) = &*runtime.state;
        let index = lock
            .lock()
            .map_err(|_| SidecarError::Io("Worksheet index lock was poisoned.".into()))?;
        let far_ahead = index.error.is_none()
            && !index.complete
            && index
                .indexed_through_row
                .map_or(range.start_row, |row| range.start_row.saturating_sub(row))
                >= RANGE_WAIT_MAX_LAG_ROWS;
        let index = if far_ahead {
            index
        } else {
            condition
                .wait_timeout_while(index, RANGE_WAIT, |current| {
                    current.error.is_none()
                        && !current.complete
                        && current
                            .indexed_through_row
                            .is_none_or(|row| row < range.end_row)
                })
                .map_err(|_| SidecarError::Io("Worksheet index wait failed.".into()))?
                .0
        };
        if let Some(error) = &index.error {
            return Err(SidecarError::Workbook(error.clone()));
        }
        let indexed_through_row = index.indexed_through_row;
        let indexing_complete = index.complete;
        let merges = index
            .merges
            .iter()
            .filter(|merge| {
                merge.start_row <= range.end_row
                    && merge.end_row >= range.start_row
                    && merge.start_column <= range.end_column
                    && merge.end_column >= range.start_column
            })
            .copied()
            .collect::<Vec<_>>();
        let hyperlinks = index
            .hyperlinks
            .iter()
            .filter(|link| {
                link.row >= range.start_row
                    && link.row <= range.end_row
                    && link.column >= range.start_column
                    && link.column <= range.end_column
            })
            .cloned()
            .collect::<Vec<_>>();
        let conditional_rules = if indexing_complete {
            index.conditional_rules.clone()
        } else {
            Vec::new()
        };
        let auto_filter = if indexing_complete {
            index.auto_filter
        } else {
            None
        };
        let auto_filter_columns = if indexing_complete {
            index.auto_filter_columns.clone()
        } else {
            Vec::new()
        };
        let data_validations = if indexing_complete {
            index.data_validations.clone()
        } else {
            Vec::new()
        };
        let sheet_protection = if indexing_complete {
            index.sheet_protection.clone()
        } else {
            None
        };
        let row_breaks = if indexing_complete {
            index.row_breaks.clone()
        } else {
            Vec::new()
        };
        let col_breaks = if indexing_complete {
            index.col_breaks.clone()
        } else {
            Vec::new()
        };
        let protected_ranges = if indexing_complete {
            index.protected_ranges.clone()
        } else {
            Vec::new()
        };
        let page_setup = if indexing_complete {
            index.page_setup.clone()
        } else {
            None
        };
        let first_chunk = range.start_row / CHUNK_ROW_COUNT;
        let last_available_row = indexed_through_row
            .map(|row| row.min(range.end_row))
            .unwrap_or(0);
        let last_chunk = last_available_row / CHUNK_ROW_COUNT;
        let paths = if indexed_through_row.is_none() || last_available_row < range.start_row {
            Vec::new()
        } else {
            (first_chunk..=last_chunk)
                .filter_map(|chunk| index.chunk_files.get(&chunk).cloned())
                .collect::<Vec<_>>()
        };
        drop(index);

        let mut cells = Vec::new();
        let mut rows = Vec::new();
        for path in paths {
            let chunk = read_chunk(&path)?;
            cells.extend(chunk.cells.into_iter().filter(|cell| {
                cell.row >= range.start_row
                    && cell.row <= range.end_row
                    && cell.column >= range.start_column
                    && cell.column <= range.end_column
            }));
            rows.extend(
                chunk
                    .rows
                    .into_iter()
                    .filter(|row| row.row >= range.start_row && row.row <= range.end_row),
            );
        }
        Ok(RangeResult {
            cells,
            rows,
            merges,
            hyperlinks,
            conditional_rules,
            auto_filter,
            auto_filter_columns,
            data_validations,
            sheet_protection,
            row_breaks,
            col_breaks,
            protected_ranges,
            page_setup,
            indexed_through_row,
            indexing_complete,
        })
    }

    /// All formula cells indexed so far; the closure analyzer polls until
    /// `indexing_complete`. Capped — a sheet over the cap sets `truncated`.
    fn read_formula_cells(&self, sheet_index: usize) -> Result<FormulaCellsResult, SidecarError> {
        let runtime = &self.runtimes[sheet_index];
        let (lock, _) = &*runtime.state;
        let index = lock
            .lock()
            .map_err(|_| SidecarError::Io("Worksheet index lock was poisoned.".into()))?;
        if let Some(error) = &index.error {
            return Err(SidecarError::Workbook(error.clone()));
        }
        Ok(FormulaCellsResult {
            cells: index.formula_cells.clone(),
            // A truncated list is unusable anyway; the groups alone could
            // exceed the response cap.
            shared_groups: if index.formula_truncated {
                Vec::new()
            } else {
                index.shared_formula_groups.clone()
            },
            indexing_complete: index.complete,
            truncated: index.formula_truncated,
        })
    }

    fn read_row_outline(&self, sheet_index: usize) -> Result<RowOutlineResult, SidecarError> {
        let runtime = &self.runtimes[sheet_index];
        let (lock, _) = &*runtime.state;
        let index = lock
            .lock()
            .map_err(|_| SidecarError::Io("Worksheet index lock was poisoned.".into()))?;
        if let Some(error) = &index.error {
            return Err(SidecarError::Workbook(error.clone()));
        }
        Ok(RowOutlineResult {
            rows: index.outline_rows.clone(),
            indexing_complete: index.complete,
        })
    }

    fn close(mut self) -> Result<(), SidecarError> {
        self.cancelled.store(true, Ordering::Release);
        for runtime in &self.runtimes {
            let (_, condition) = &*runtime.state;
            condition.notify_all();
        }
        for runtime in &mut self.runtimes {
            runtime.walk = None;
            if let Some(handle) = runtime.handle.take() {
                let _ = handle.join();
            }
        }
        let cache_result = if self.cache_directory.exists() {
            fs::remove_dir_all(&self.cache_directory)
        } else {
            Ok(())
        };
        cache_result?;
        Ok(())
    }
}

/// The walk of a sheet kept between polls when it runs without a thread
type SheetWalk = Pin<Box<dyn Future<Output = ()>>>;

struct SheetRuntime {
    worksheet_path: String,
    state: Arc<(Mutex<SheetIndex>, Condvar)>,
    /// Indexing has begun, on a thread or inline.
    started: bool,
    handle: Option<JoinHandle<()>>,
    /// Without a thread: the walk until it ends, carried on by the readers
    /// and `index_step`.
    walk: Option<SheetWalk>,
}

impl SheetRuntime {
    fn new(worksheet_path: String) -> Self {
        Self {
            worksheet_path,
            state: Arc::new((Mutex::new(SheetIndex::default()), Condvar::new())),
            started: false,
            handle: None,
            walk: None,
        }
    }
}

#[derive(Default)]
struct SheetIndex {
    indexed_through_row: Option<usize>,
    complete: bool,
    error: Option<String>,
    chunk_files: HashMap<usize, PathBuf>,
    merges: Vec<MergedRange>,
    hyperlinks: Vec<HyperlinkRecord>,
    conditional_rules: Vec<ConditionalRule>,
    auto_filter: Option<MergedRange>,
    auto_filter_columns: Vec<FilterColumnCriteria>,
    data_validations: Vec<DataValidationRule>,
    sheet_protection: Option<SheetProtectionInfo>,
    row_breaks: Vec<usize>,
    col_breaks: Vec<usize>,
    protected_ranges: Vec<ProtectedRangeInfo>,
    page_setup: Option<PagePrintInfo>,
    /// Formula cells collected while indexing, capped at MAX_FORMULA_CELLS.
    /// Shared-formula followers are not counted: they live in
    /// `shared_formula_groups`, published once indexing completes.
    formula_cells: Vec<CellRecord>,
    formula_truncated: bool,
    shared_formula_groups: Vec<SharedFormulaGroup>,
    outline_rows: Vec<RowOutlineEntry>,
}

#[derive(Debug)]
struct SheetDeclaration {
    name: String,
    sheet_id: String,
    relationship_id: String,
    hidden: bool,
    very_hidden: bool,
}
