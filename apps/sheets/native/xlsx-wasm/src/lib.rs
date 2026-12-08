//! Browser entry point of the xlsx engine, built for wasm32-wasip1 as a reactor.
//!
//! The host (a Web Worker) writes the workbook into a preopened directory and
//! then sends the same JSON requests the desktop sidecar speaks, one buffer in
//! and one buffer out. Only the commands the web viewer, its formula values and
//! its save need are answered: the save plans in the worker and calls the
//! archive commands.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use xlsx_sidecar::archive::{
    EntryContent, archive_manifest, read_entries_to_dir, save_archive, scan_entries_for_text,
};
use xlsx_sidecar::recalc::{
    RecalcBounds, RecalcCache, RecalcEdit, RecalcRead, check_recalc_bounds, recalc_cells,
};
use xlsx_sidecar::{CellRange, SidecarError, WorkbookSessions};

const PROTOCOL_VERSION: u8 = 1;

fn default_locale() -> String {
    "zh".to_owned()
}

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
enum Command {
    Open {
        path: PathBuf,
        #[serde(default = "default_locale")]
        locale: String,
        #[serde(default, rename = "shortDateFormat")]
        short_date_format: Option<String>,
    },
    ReadRange {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "sheetId")]
        sheet_id: String,
        range: CellRange,
    },
    Close {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    #[serde(rename_all = "camelCase")]
    ReadMedia {
        session_id: String,
        visual_id: String,
    },
    #[serde(rename_all = "camelCase")]
    ReadFormulaCells {
        session_id: String,
        sheet_id: String,
    },
    /// Evaluates the workbook at `path` with the session's pending edits; the
    /// engine keeps the imported model for the next call on the same file
    RecalcCells {
        path: PathBuf,
        #[serde(default)]
        edits: Vec<RecalcEdit>,
        #[serde(default)]
        reads: Vec<RecalcRead>,
    },
    /// Frees the formula model kept for `path`: the worker sends it when it drops the file
    ForgetRecalc { path: PathBuf },
    #[serde(rename_all = "camelCase")]
    ArchiveManifest { path: PathBuf },
    #[serde(rename_all = "camelCase")]
    ReadEntries {
        path: PathBuf,
        entries: Vec<String>,
        output_dir: PathBuf,
    },
    #[serde(rename_all = "camelCase")]
    ScanEntries {
        path: PathBuf,
        entries: Vec<String>,
        needle: String,
    },
    #[serde(rename_all = "camelCase")]
    SaveArchive {
        source_path: PathBuf,
        target_path: PathBuf,
        replacements: Vec<EntryContent>,
        removals: Vec<String>,
        additions: Vec<EntryContent>,
    },
    /// Carries indexing that `read_range` left partway on by up to `chunks`
    /// chunks; the worker sends it while no request waits
    IndexStep { chunks: usize },
    #[serde(other)]
    Unsupported,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    version: u8,
    request_id: String,
    #[serde(flatten)]
    command: Command,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SuccessResponse<'a, T: Serialize> {
    version: u8,
    request_id: &'a str,
    ok: bool,
    result: T,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorResponse<'a> {
    version: u8,
    request_id: &'a str,
    ok: bool,
    error: ErrorBody,
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}

#[derive(Serialize)]
struct ClosedResult {
    closed: bool,
}

#[derive(Serialize)]
struct ForgottenResult {
    forgotten: bool,
}

#[derive(Serialize)]
struct PendingResult {
    pending: bool,
}

#[derive(Serialize)]
struct EntriesResult<T: Serialize> {
    entries: T,
}

#[derive(Serialize)]
struct MatchesResult {
    matches: Vec<String>,
}

fn serialize_failure(request_id: &str, code: &'static str, message: String) -> Vec<u8> {
    let response = ErrorResponse {
        version: PROTOCOL_VERSION,
        request_id,
        ok: false,
        error: ErrorBody { code, message },
    };
    serde_json::to_vec(&response).unwrap_or_else(|_| b"{}".to_vec())
}

fn serialize_error(request_id: &str, error: SidecarError) -> Vec<u8> {
    let code = match error {
        SidecarError::InvalidRequest(_) => "invalid_request",
        SidecarError::Io(_) => "io_error",
        SidecarError::Workbook(_) => "workbook_error",
        SidecarError::Refused(_) => "recalc_refused",
        SidecarError::Cancelled => "cancelled",
    };
    serialize_failure(request_id, code, error.to_string())
}

/// Serializes the typed result directly to JSON bytes without building an
/// intermediate `serde_json::Value` tree, avoiding double allocation on large
/// `read_range` and `open` payloads in linear memory.
fn serialize_result<T: Serialize>(request_id: &str, result: Result<T, SidecarError>) -> Vec<u8> {
    match result {
        Ok(value) => {
            let response = SuccessResponse {
                version: PROTOCOL_VERSION,
                request_id,
                ok: true,
                result: value,
            };
            match serde_json::to_vec(&response) {
                Ok(bytes) => bytes,
                Err(error) => serialize_error(request_id, SidecarError::from(error)),
            }
        }
        Err(error) => serialize_error(request_id, error),
    }
}

/// What the formula engine may import in a page: about 460 bytes of memory per
/// cell while it imports, in an instance of its own. Measured on the package
/// (the cells it really holds, the XML it really inflates to), not on the
/// `<dimension>` the open reports, which a producer writes as it likes.
const RECALC_BOUNDS: RecalcBounds = RecalcBounds {
    max_cells: 1_000_000,
    max_xml_bytes: 256 * 1024 * 1024,
};

thread_local! {
    static SESSIONS: RefCell<WorkbookSessions> = RefCell::new(WorkbookSessions::new());
    static RECALC: RefCell<RecalcCache> = RefCell::new(RecalcCache::new());
    /// Files that passed RECALC_BOUNDS: a /work file never changes under its
    /// name, so each is measured once until the worker forgets it
    static ADMITTED: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

fn admit(path: &Path) -> Result<(), SidecarError> {
    if ADMITTED.with(|admitted| admitted.borrow().contains(path)) {
        return Ok(());
    }
    check_recalc_bounds(path, RECALC_BOUNDS)?;
    ADMITTED.with(|admitted| admitted.borrow_mut().insert(path.to_path_buf()));
    Ok(())
}

fn handle(request: Request) -> Vec<u8> {
    let request_id = request.request_id;
    if request.version != PROTOCOL_VERSION {
        return serialize_failure(
            &request_id,
            "unsupported_version",
            "Unsupported sidecar protocol version.".into(),
        );
    }
    let command = match request.command {
        Command::Unsupported => {
            return serialize_failure(
                &request_id,
                "unsupported_on_web",
                "This command is not available in the web build.".into(),
            );
        }
        Command::RecalcCells { path, edits, reads } => {
            let result = admit(&path).and_then(|()| {
                RECALC.with(|cache| recalc_cells(&mut cache.borrow_mut(), &path, &edits, &reads))
            });
            return serialize_result(&request_id, result);
        }
        Command::ForgetRecalc { path } => {
            RECALC.with(|cache| cache.borrow_mut().purge(&path));
            ADMITTED.with(|admitted| admitted.borrow_mut().remove(&path));
            return serialize_result(&request_id, Ok(ForgottenResult { forgotten: true }));
        }
        command => command,
    };
    SESSIONS.with(|sessions| {
        let mut sessions = sessions.borrow_mut();
        match command {
            Command::Open {
                path,
                locale,
                short_date_format,
            } => serialize_result(
                &request_id,
                sessions.open_with_locale(
                    &path,
                    &locale,
                    short_date_format.as_deref(),
                    &AtomicBool::new(false),
                ),
            ),
            Command::ReadRange {
                session_id,
                sheet_id,
                range,
            } => serialize_result(
                &request_id,
                sessions.read_range(&session_id, &sheet_id, &range),
            ),
            Command::Close { session_id } => serialize_result(
                &request_id,
                sessions
                    .close(&session_id)
                    .map(|()| ClosedResult { closed: true }),
            ),
            Command::ReadMedia {
                session_id,
                visual_id,
            } => serialize_result(&request_id, sessions.read_media(&session_id, &visual_id)),
            Command::ReadFormulaCells {
                session_id,
                sheet_id,
            } => serialize_result(
                &request_id,
                sessions.read_formula_cells(&session_id, &sheet_id),
            ),
            Command::ArchiveManifest { path } => serialize_result(
                &request_id,
                archive_manifest(&path).map(|entries| EntriesResult { entries }),
            ),
            Command::ReadEntries {
                path,
                entries,
                output_dir,
            } => serialize_result(
                &request_id,
                read_entries_to_dir(&path, &entries, &output_dir)
                    .map(|extracted| EntriesResult { entries: extracted }),
            ),
            Command::ScanEntries {
                path,
                entries,
                needle,
            } => serialize_result(
                &request_id,
                scan_entries_for_text(&path, &entries, &needle)
                    .map(|matches| MatchesResult { matches }),
            ),
            Command::SaveArchive {
                source_path,
                target_path,
                replacements,
                removals,
                additions,
            } => serialize_result(
                &request_id,
                save_archive(
                    &source_path,
                    &target_path,
                    &replacements,
                    &removals,
                    &additions,
                    &[],
                ),
            ),
            Command::IndexStep { chunks } => serialize_result(
                &request_id,
                Ok(PendingResult {
                    pending: sessions.index_step(chunks),
                }),
            ),
            Command::Unsupported | Command::RecalcCells { .. } | Command::ForgetRecalc { .. } => {
                unreachable!("answered above")
            }
        }
    })
}

fn respond(input: &[u8]) -> Vec<u8> {
    match serde_json::from_slice::<Request>(input) {
        Ok(request) => handle(request),
        Err(error) => serialize_failure("", "invalid_request", error.to_string()),
    }
}

/// Hands the host a buffer of `len` bytes to fill before calling `seu_call`.
#[unsafe(no_mangle)]
pub extern "C" fn seu_alloc(len: u32) -> *mut u8 {
    Box::into_raw(vec![0u8; len as usize].into_boxed_slice()).cast::<u8>()
}

/// Releases a buffer from `seu_alloc` or a response from `seu_call`, with the same length.
///
/// # Safety
/// `ptr` and `len` must be exactly a pointer and length this module handed out, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn seu_free(ptr: *mut u8, len: u32) {
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len as usize)) });
}

/// Runs one JSON request and returns `(response pointer << 32) | response length`.
///
/// # Safety
/// `ptr` and `len` must describe a readable buffer, normally one from `seu_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn seu_call(ptr: *const u8, len: u32) -> u64 {
    let input = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    let body = respond(input);
    let length = body.len() as u64;
    let pointer = Box::into_raw(body.into_boxed_slice()).cast::<u8>() as usize as u64;
    (pointer << 32) | length
}
