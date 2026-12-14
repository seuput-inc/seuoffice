//! `apps/html/src/main/asset-lifecycle.ts`.
//!
//! The app-owned images of an HTML document: the `assets/` folder next to it
//! and the list (`.seuoffice-assets.json`) of the files the app made there,
//! what the saved text still points at, and what is deleted when nothing does.
//!
//! Read-modify-write cycles share one manifest lock across HTML and Markdown.
//! Request-owned variants stage IO outside admission and admit only native effects.
//!
//! Text offsets are UTF-16 code units, as in JavaScript: the scanners walk a
//! `Vec<u16>` of the text (the line-start quirks of `markdownCodeRanges` show
//! in the offsets, so they cannot be bytes). A slice that cuts a surrogate pair
//! cannot be held by a Rust string and comes out as U+FFFD.

use std::collections::HashSet;
use std::fs;
use std::io;

use jscompat::node_path::host::{
    SEP, basename, dirname, extname, is_absolute, join, relative, resolve,
};
use jscompat::{
    JsMap, JsObject, JsonValue, RegexLimit, decode_uri_component, js_regex, json_parse,
    json_stringify_pretty, slice_utf16, sort_by_number, string_less_than,
};
use serde::{Deserialize, Serialize};

use crate::html::atomic_write::atomic_write_file;
use crate::html::old_names::{ASSET_MANIFEST_FILENAME_WRITTEN, OLD_ASSET_MANIFEST_FILENAMES};
use crate::markdown::asset_scan::{
    DestinationRange, HtmlQuote, encode_html_attribute_replacement, html_image_source_ranges_only,
    scan_image_sources_units as scan_image_sources,
};
use crate::node_fs::{
    NodeError, exists_sync, lstat, mkdir_recursive, namespaced, read_file, realpath,
    rm_file_strict as rm, sha256_file, stat, write_file_new,
};
use crate::packages::i18n::existing_or_current;

pub(crate) mod effects;
use effects::{AssetAdmission, Effects, Session};
pub use effects::{CapturedAssetOutput, PreparedAssetOwnership, PrivateAssetPayload};

pub const ASSET_MANIFEST_FILENAME: &str = ".seuoffice-assets.json";

/// never a picture's name: the list, under its current or an earlier name
pub(crate) fn is_manifest_name(name: &str) -> bool {
    name == ASSET_MANIFEST_FILENAME || OLD_ASSET_MANIFEST_FILENAMES.contains(&name)
}

type Res<T> = Result<T, NodeError>;

/// `new Error(message)`
fn plain(message: impl Into<String>) -> NodeError {
    NodeError::plain(message)
}

/// `errorCode(error)`
fn error_code(error: &NodeError) -> &'static str {
    error.code.unwrap_or("")
}

/// what a search that stopped at the backtrack bound throws
fn limit(stop: RegexLimit) -> NodeError {
    plain(stop.to_string())
}

fn copy_file_excl(from: &str, to: &str) -> Res<()> {
    crate::node_fs::copy_file(from, to, true)
}

// ---------- JavaScript helpers ----------

/// `delete record[key]`
fn delete<V: Clone>(record: &mut JsObject<V>, key: &str) {
    if record.get(key).is_none() {
        return;
    }
    // Object.keys order is kept: array indices first, the rest as set
    *record = record
        .entries()
        .into_iter()
        .filter(|(name, _)| *name != key)
        .map(|(name, value)| (name.to_owned(), value.clone()))
        .collect();
}

fn keys_of<V>(record: &JsObject<V>) -> Vec<String> {
    record
        .entries()
        .into_iter()
        .map(|(key, _)| key.to_owned())
        .collect()
}

/// `names.sort()`: by UTF-16 code units
fn sort_names(names: &mut [String]) {
    sort_by_number(names, |a, b| {
        if string_less_than(a, b) {
            -1.0
        } else if string_less_than(b, a) {
            1.0
        } else {
            0.0
        }
    });
}

/// `[...new Set([...first, ...second])].sort()`
fn union_sorted(first: &[String], second: &[String]) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for name in first.iter().chain(second) {
        if seen.insert(name) {
            out.push(name.clone());
        }
    }
    sort_names(&mut out);
    out
}

fn locale_compare(a: &str, b: &str) -> f64 {
    match crate::common::locale_compare(a, b) {
        std::cmp::Ordering::Less => -1.0,
        std::cmp::Ordering::Equal => 0.0,
        std::cmp::Ordering::Greater => 1.0,
    }
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

// ---------- the manifest ----------

dto! {
    /// `OwnedAssetRecord`
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] pub struct OwnedAssetRecord { pub name: String, pub sha256: String }
}

/// `OwnedAssetManifest` (its `version` is always 1)
#[derive(Debug, Clone)]
pub struct OwnedAssetManifest {
    pub files: Vec<OwnedAssetRecord>,
    /// HTML file name -> app-owned files referenced by its last successful save.
    pub documents: JsObject<Vec<String>>,
    /// Newly created files stay protected until their owning document successfully saves.
    pub pending: JsObject<Vec<String>>,
}

impl OwnedAssetManifest {
    /// the object `OwnedAssetManifest` is, as JSON
    pub fn to_json(&self) -> serde_json::Value {
        sobj! { "version" => serde_json::Value::from(1), "files" => serde_json::to_value(&self.files).expect("records print"), "documents" => serde_json::to_value(&self.documents).expect("references print"), "pending" => serde_json::to_value(&self.pending).expect("references print") }
    }

    /// alias matching the Markdown module's API
    pub fn to_value(&self) -> serde_json::Value {
        self.to_json()
    }

    fn to_js(&self) -> JsonValue {
        let refs = |record: &JsObject<Vec<String>>| {
            JsonValue::Object(
                record
                    .entries()
                    .into_iter()
                    .map(|(key, names)| {
                        (
                            key.to_owned(),
                            JsonValue::Array(
                                names.iter().cloned().map(JsonValue::String).collect(),
                            ),
                        )
                    })
                    .collect(),
            )
        };
        let files = self
            .files
            .iter()
            .map(|record| {
                JsonValue::Object(
                    [
                        ("name".to_owned(), JsonValue::String(record.name.clone())),
                        (
                            "sha256".to_owned(),
                            JsonValue::String(record.sha256.clone()),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                )
            })
            .collect();
        JsonValue::Object(
            [
                ("version".to_owned(), JsonValue::Number(1.0)),
                ("files".to_owned(), JsonValue::Array(files)),
                ("documents".to_owned(), refs(&self.documents)),
                ("pending".to_owned(), refs(&self.pending)),
            ]
            .into_iter()
            .collect(),
        )
    }
}

dto! {
    /// `AssetRewrite`
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] pub struct AssetRewrite { pub from: String, pub to: String }
    /// `ReconcileResult`
    #[derive(Debug, Clone, Default, PartialEq, Serialize)] pub struct ReconcileResult { pub deleted: Vec<String>, pub preserved: Vec<String>, pub errors: Vec<String> }
    /// `PreparedSaveAsAssets`
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] pub struct PreparedSaveAsAssets { #[serde(rename = "targetDocumentPath")] pub target_document_path: String, pub text: String, #[serde(rename = "imageSources")] pub image_sources: Vec<String>, pub rewrites: Vec<AssetRewrite>, pub created: Vec<OwnedAssetRecord>, #[serde(skip)] pub ownership: Option<PreparedAssetOwnership>, #[serde(skip)] pub staging_diagnostics: Vec<String> }
}

/// `emptyManifest()`
fn empty_manifest() -> OwnedAssetManifest {
    OwnedAssetManifest {
        files: Vec::new(),
        documents: JsObject::new(),
        pending: JsObject::new(),
    }
}

/// `assetsDirFor(documentPath)`
pub(crate) fn assets_dir_for(document_path: &str) -> String {
    join(&[&dirname(&resolve(&[document_path])), "assets"])
}

/// `documentKey(documentPath)`
pub(crate) fn document_key(document_path: &str) -> String {
    basename(&resolve(&[document_path]), None)
}

/// `manifestPathIn(assetsDir)`: an assets folder an earlier version made keeps
/// its list under the name it was given.
pub(crate) fn manifest_path_in(assets_dir: &str) -> String {
    let name = existing_or_current(
        ASSET_MANIFEST_FILENAME,
        &OLD_ASSET_MANIFEST_FILENAMES,
        |old| exists_sync(&join(&[assets_dir, old])),
        None,
    );
    // neither exists: a new folder gets the name 0.12.37 can read
    if name == ASSET_MANIFEST_FILENAME && !exists_sync(&join(&[assets_dir, &name])) {
        return join(&[assets_dir, ASSET_MANIFEST_FILENAME_WRITTEN]);
    }
    join(&[assets_dir, &name])
}

/// `isSafeAssetName(name)`
pub(crate) fn is_safe_asset_name(name: &str) -> bool {
    let length = utf16_len(name);
    length > 0
        && length <= 180
        && name != "."
        && name != ".."
        && !is_manifest_name(name)
        && basename(name, None) == name
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

/// `replaceControlCharacters(value)`
fn replace_control_characters(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if (character as u32) < 32 {
                '_'
            } else {
                character
            }
        })
        .collect()
}

/// `sanitizeAssetName(input)`: path.win32.basename reads a leading `<letter>:`
/// as a drive prefix and strips it before the sanitizer ever sees the colon, so
/// colons are replaced first.
pub(crate) fn sanitize_asset_name(input: &str) -> String {
    let raw = basename(&input.replace('\\', "/").replace(':', "_"), None);
    let raw_ext = extname(&raw);
    let ext = if js_regex!(r"^\.[a-z0-9]{1,10}$", "i").test(&raw_ext) {
        raw_ext.to_lowercase()
    } else {
        String::new()
    };
    let max_stem = 140 - ext.len();
    let stem = replace_control_characters(&raw[..raw.len() - raw_ext.len()]);
    let stem = js_regex!(r#"[/\\:*?"<>|#%]+"#).replace_all(&stem, |_| "_".to_owned());
    let stem = js_regex!(r"\s+").replace_all(&stem, |_| "_".to_owned());
    let stem = js_regex!(r"^\.+").replace_all(&stem, |_| String::new());
    let stem = slice_utf16(&stem, 0.0, Some(max_stem as f64));
    let stem = js_regex!(r"[. ]+$").replace_all(&stem, |_| String::new());
    let stem = if stem.is_empty() {
        "image".to_owned()
    } else {
        stem
    };
    let name = format!("{stem}{ext}");
    if is_manifest_name(&name) {
        format!("image-{name}")
    } else {
        name
    }
}

/// `nameWithSuffix(name, suffix)`
pub(crate) fn name_with_suffix(name: &str, suffix: usize) -> String {
    if suffix == 0 {
        return name.to_owned();
    }
    let ext = extname(name);
    let stem = basename(name, if ext.is_empty() { None } else { Some(&ext) });
    format!("{stem}-{suffix}{ext}")
}

/// the `documents` and `pending` tables of `normalizedManifest`, whose words
/// differ: `what` is `document` or `pending`
fn normalized_references(
    raw: Option<std::borrow::Cow<'_, JsonValue>>,
    what: &str,
) -> Res<JsObject<Vec<String>>> {
    let mut out: JsObject<Vec<String>> = JsObject::new();
    let Some(raw) = raw else {
        return Ok(out);
    };
    let JsonValue::Object(table) = &*raw else {
        return Err(plain(format!("asset manifest has bad {what} references")));
    };
    for (key, names) in table.entries() {
        let JsonValue::Array(names) = names else {
            return Err(plain(format!(
                "asset manifest has unsafe {what} references"
            )));
        };
        if !is_safe_asset_name(key) {
            return Err(plain(format!(
                "asset manifest has unsafe {what} references"
            )));
        }
        let mut unique: Vec<String> = Vec::new();
        for name in names {
            match name {
                JsonValue::String(text) if is_safe_asset_name(text) => {
                    if !unique.contains(text) {
                        unique.push(text.clone());
                    }
                }
                _ => {
                    return Err(plain(format!(
                        "asset manifest has unsafe {what} references"
                    )));
                }
            }
        }
        sort_names(&mut unique);
        out.set(key, unique);
    }
    Ok(out)
}

/// `normalizedManifest(value)`
fn normalized_manifest(value: &JsonValue) -> Res<OwnedAssetManifest> {
    match value {
        JsonValue::Object(_) | JsonValue::Array(_) => {}
        _ => return Err(plain("asset manifest is not an object")),
    }
    let files_raw = value.get("files");
    let version_is_one =
        matches!(value.get("version").as_deref(), Some(JsonValue::Number(x)) if *x == 1.0);
    let Some(JsonValue::Array(items)) = files_raw.as_deref().filter(|_| version_is_one) else {
        return Err(plain("asset manifest has an unsupported format"));
    };

    let mut files: Vec<OwnedAssetRecord> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for item in items {
        if !matches!(item, JsonValue::Object(_) | JsonValue::Array(_)) {
            return Err(plain("asset manifest has a bad file entry"));
        }
        let name = item.get("name");
        let sha256 = item.get("sha256");
        match (name.as_deref(), sha256.as_deref()) {
            (Some(JsonValue::String(name)), Some(JsonValue::String(sha256)))
                if is_safe_asset_name(name)
                    && js_regex!(r"^[a-f0-9]{64}$").test(sha256)
                    && !seen.contains(name) =>
            {
                seen.insert(name.clone());
                files.push(OwnedAssetRecord {
                    name: name.clone(),
                    sha256: sha256.clone(),
                });
            }
            _ => return Err(plain("asset manifest has an unsafe file entry")),
        }
    }

    let documents = normalized_references(value.get("documents"), "document")?;
    let pending = normalized_references(value.get("pending"), "pending")?;

    sort_by_number(&mut files, |a, b| locale_compare(&a.name, &b.name));
    Ok(OwnedAssetManifest {
        files,
        documents,
        pending,
    })
}

dto! {
    /// Parameterization shared between HTML and Markdown asset lifecycles.
    pub(crate) struct AssetDialect { pub kind: &'static str, pub dir_error: &'static str, pub exhausted_error: &'static str, pub scan_css: bool, pub is_sibling_name: fn(&str) -> bool, pub extract: fn(&str) -> Res<Vec<String>>, pub rewrite: fn(&str, &JsMap<String>) -> Res<String> }
}

const HTML_DIALECT: AssetDialect = AssetDialect {
    kind: "html",
    dir_error: "html assets path must be a real directory",
    exhausted_error: "html asset name space exhausted",
    scan_css: true,
    is_sibling_name: |name| js_regex!(r"\.html?$", "i").test(name),
    extract: |text| extract_html_image_sources(text).map_err(limit),
    rewrite: |text, rewrites| rewrite_html_image_sources(text, rewrites).map_err(limit),
};

/// `existingAssetsDir(documentPath)`
fn existing_assets_dir(document_path: &str, d: &AssetDialect) -> Res<Option<String>> {
    let assets_dir = assets_dir_for(document_path);
    match lstat(&assets_dir) {
        Ok(info) => {
            if !info.is_dir() || info.file_type().is_symlink() {
                return Err(plain(d.dir_error));
            }
            Ok(Some(assets_dir))
        }
        Err(error) => {
            if error_code(&error) == "ENOENT" {
                Ok(None)
            } else {
                Err(error)
            }
        }
    }
}

/// `ensureAssetsDir(documentPath)`
fn ensure_assets_dir(document_path: &str, d: &AssetDialect) -> Res<String> {
    if let Some(existing) = existing_assets_dir(document_path, d)? {
        return Ok(existing);
    }
    let assets_dir = assets_dir_for(document_path);
    mkdir_recursive(&assets_dir)?;
    let info = lstat(&assets_dir)?;
    if !info.is_dir() || info.file_type().is_symlink() {
        return Err(plain(d.dir_error));
    }
    Ok(assets_dir)
}

/// `assertSafeManifestFile(path)`
pub(crate) fn assert_safe_manifest_file(path: &str) -> Res<()> {
    match lstat(path) {
        Ok(info) => {
            if !info.is_file() || info.file_type().is_symlink() {
                return Err(plain("asset manifest path must be a real file"));
            }
            Ok(())
        }
        Err(error) => {
            if error_code(&error) != "ENOENT" {
                return Err(error);
            }
            Ok(())
        }
    }
}

/// `readManifestUnlocked(documentPath, manifestPath)`
fn read_manifest_unlocked(
    document_path: &str,
    manifest_path: &str,
    d: &AssetDialect,
) -> Res<OwnedAssetManifest> {
    if existing_assets_dir(document_path, d)?.is_none() {
        return Ok(empty_manifest());
    }
    let read = assert_safe_manifest_file(manifest_path).and_then(|()| read_file(manifest_path));
    let bytes = match read {
        Ok(bytes) => bytes,
        Err(error) => {
            if error_code(&error) == "ENOENT" {
                return Ok(empty_manifest());
            }
            return Err(error);
        }
    };
    match json_parse(&String::from_utf8_lossy(&bytes)) {
        Ok(value) => normalized_manifest(&value),
        Err(_) => Err(plain("asset manifest is invalid JSON")),
    }
}

/// `writeManifestUnlocked(documentPath, manifest, manifestPath)`
fn write_manifest_unlocked(
    document_path: &str,
    manifest: &OwnedAssetManifest,
    manifest_path: &str,
    d: &AssetDialect,
) -> Res<()> {
    ensure_assets_dir(document_path, d)?;
    let normalized = normalized_manifest(&manifest.to_js())?;
    let text = format!("{}\n", json_stringify_pretty(&normalized.to_js(), 2));
    assert_safe_manifest_file(manifest_path)?;
    atomic_write_file(manifest_path, text.as_bytes())
}

fn read_manifest_scoped(session: &mut Session, manifest_path: &str) -> Res<OwnedAssetManifest> {
    let Some(bytes) = session.read_manifest(manifest_path)? else {
        return Ok(empty_manifest());
    };
    match json_parse(&String::from_utf8_lossy(&bytes)) {
        Ok(value) => normalized_manifest(&value),
        Err(_) => Err(plain("asset manifest is invalid JSON")),
    }
}

fn write_manifest_scoped(
    session: &mut Session,
    manifest: &OwnedAssetManifest,
    manifest_path: &str,
    effects: &mut Effects<'_, '_>,
) -> Res<()> {
    let normalized = normalized_manifest(&manifest.to_js())?;
    let text = format!("{}\n", json_stringify_pretty(&normalized.to_js(), 2));
    session.write_manifest(manifest_path, text.as_bytes(), effects)
}

/// `withManifestLock(documentPath, run)`: `run` gets the manifest path,
/// resolved once with the lock held.
fn with_manifest_lock<T>(document_path: &str, run: impl FnOnce(&str) -> Res<T>) -> Res<T> {
    let lock = effects::manifest_lock(document_path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    run(&manifest_path_in(&assets_dir_for(document_path)))
}

/// `addOwnedRecord(documentPath, record)`
fn add_owned_record(document_path: &str, record: &OwnedAssetRecord, d: &AssetDialect) -> Res<()> {
    with_manifest_lock(document_path, |manifest_path| {
        let mut manifest = read_manifest_unlocked(document_path, manifest_path, d)?;
        let existing = manifest.files.iter().find(|file| file.name == record.name);
        if let Some(existing) = existing {
            if existing.sha256 != record.sha256 {
                return Err(plain(
                    "asset manifest already owns a different file with this name",
                ));
            }
        } else {
            manifest.files.push(record.clone());
        }
        let key = document_key(document_path);
        let current = manifest.pending.get(&key).cloned().unwrap_or_default();
        manifest.pending.set(
            key,
            union_sorted(&current, std::slice::from_ref(&record.name)),
        );
        write_manifest_unlocked(document_path, &manifest, manifest_path, d)
    })
}

/// `createOwnedAsset(documentPath, preferredName, create)`
fn create_owned_asset(
    document_path: &str,
    preferred_name: &str,
    create: &dyn Fn(&str) -> Res<()>,
    d: &AssetDialect,
) -> Res<String> {
    let assets_dir = ensure_assets_dir(document_path, d)?;
    let base = sanitize_asset_name(preferred_name);
    for suffix in 0..100_000 {
        let name = name_with_suffix(&base, suffix);
        let target = join(&[&assets_dir, &name]);
        if let Err(error) = create(&target) {
            if error_code(&error) == "EEXIST" {
                continue;
            }
            return Err(error);
        }
        let added = sha256_file(&target).and_then(|sha256| {
            add_owned_record(
                document_path,
                &OwnedAssetRecord {
                    name: name.clone(),
                    sha256,
                },
                d,
            )
        });
        return match added {
            Ok(()) => Ok(format!("assets/{name}")),
            Err(error) => {
                let _ = rm(&target);
                Err(error)
            }
        };
    }
    Err(plain(d.exhausted_error))
}

pub(crate) fn copy_image_into_owned_assets_with(
    document_path: &str,
    source_path: &str,
    d: &AssetDialect,
) -> Res<String> {
    create_owned_asset(
        document_path,
        &basename(source_path, None),
        &|target| copy_file_excl(source_path, target),
        d,
    )
}

pub(crate) fn write_image_into_owned_assets_with(
    document_path: &str,
    preferred_name: &str,
    bytes: &[u8],
    d: &AssetDialect,
) -> Res<String> {
    create_owned_asset(
        document_path,
        preferred_name,
        &|target| write_file_new(target, bytes),
        d,
    )
}

/// `copyImageIntoOwnedAssets(documentPath, sourcePath)`
pub fn copy_image_into_owned_assets(document_path: &str, source_path: &str) -> Res<String> {
    copy_image_into_owned_assets_with(document_path, source_path, &HTML_DIALECT)
}

/// `writeImageIntoOwnedAssets(documentPath, preferredName, bytes)`
pub fn write_image_into_owned_assets(
    document_path: &str,
    preferred_name: &str,
    bytes: &[u8],
) -> Res<String> {
    write_image_into_owned_assets_with(document_path, preferred_name, bytes, &HTML_DIALECT)
}

// ---------- local sources ----------

/// `decodeLocalSource(source)`
pub(crate) fn decode_local_source(source: &str) -> Option<String> {
    let trimmed = jscompat::trim(source);
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || js_regex!(r"^[a-zA-Z]:[\\/]").test(trimmed)
        || js_regex!(r"^[a-z][a-z0-9+.-]*:", "i").test(trimmed)
    {
        return None;
    }
    decode_uri_component(trimmed).ok()
}

/// `isPathInside(root, candidate)`
fn is_path_inside(root: &str, candidate: &str) -> bool {
    let from_root = relative(root, candidate);
    !from_root.is_empty()
        && from_root != ".."
        && !from_root.starts_with(&format!("..{SEP}"))
        && !is_absolute(&from_root)
}

/// `resolveSafeRelativeImagePath(documentPath, source)`: the real path of a
/// file a relative reference names inside the document's folder
pub fn resolve_safe_relative_image_path(document_path: &str, source: &str) -> Option<String> {
    let decoded = decode_local_source(source).filter(|decoded| !decoded.is_empty())?;
    let document_dir = dirname(&resolve(&[document_path]));
    let candidate = resolve(&[
        &document_dir,
        &js_regex!(r"[\\/]").replace_all(&decoded, |_| SEP.to_owned()),
    ]);
    if !is_path_inside(&document_dir, &candidate) {
        return None;
    }
    // Promise.all of the three: the first to fail decides, and none matters here
    let real_document_dir = realpath(&document_dir).ok()?;
    let real_candidate = realpath(&candidate).ok()?;
    let info = stat(&candidate).ok()?;
    if !info.is_file() || !is_path_inside(&real_document_dir, &real_candidate) {
        return None;
    }
    Some(real_candidate)
}

/// `ownedNameForSource(source)`
pub(crate) fn owned_name_for_source(source: &str) -> Option<String> {
    let decoded = decode_local_source(source).filter(|decoded| !decoded.is_empty())?;
    let decoded = decoded.replace('\\', "/");
    let parts: Vec<&str> = decoded
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts.len() != 2
        || parts[0].to_lowercase() != "assets"
        || parts.contains(&"..")
        || !is_safe_asset_name(parts[1])
    {
        return None;
    }
    Some(parts[1].to_owned())
}

// ---------- scanning text ----------

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn text_of(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// `isInDocDir(target, dir, separator)`: the html-asset:// serve gate. Root
/// directories ("/", "C:\\") already end in a separator, so `dir + sep` would
/// 403 every sibling image of a root document.
pub fn is_in_doc_dir(target: &str, dir: &str, separator: &str) -> bool {
    if target == dir {
        return false;
    }
    let prefix = if dir.ends_with(separator) {
        dir.to_owned()
    } else {
        format!("{dir}{separator}")
    };
    target.starts_with(&prefix)
}

/// `extractHtmlImageSources(markdown)`
pub fn extract_html_image_sources(markdown: &str) -> Result<Vec<String>, RegexLimit> {
    Ok(scan_image_sources(&units(markdown))?
        .ranges
        .into_iter()
        .map(|range| range.source)
        .collect())
}

/// `extractDocumentImageSources(html)`: the `<img src>` references of an HTML
/// document, read with no Markdown semantics: an indented line is
/// pretty-printed markup, not a code block, and `![alt](src)` is literal text.
pub fn extract_document_image_sources(html: &str) -> Vec<String> {
    html_image_source_ranges_only(&units(html))
        .ranges
        .into_iter()
        .map(|range| range.source)
        .collect()
}

/// `CssUrlMatch`; offsets are UTF-16 code units
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CssUrlMatch {
    pub start: usize,
    pub end: usize,
    pub source: String,
    /// the delimiter as written, so a rewrite reproduces it (`&quot;` inside a style attribute)
    pub quote: String,
}

/// `scanCssUrls(text)`: every CSS `url(...)` reference: `<style>` rules and
/// inline style attributes alike. A DOM serializer escapes the quotes inside a
/// style attribute, so `url(&quot;...&quot;)` and `url(&#39;...&#39;)` count as
/// quoted too.
pub fn scan_css_urls(text: &str) -> Vec<CssUrlMatch> {
    let pattern = js_regex!(
        r#"url\(\s*(?:"([^"\n]*)"|'([^'\n]*)'|(&quot;|&#34;|&#39;|&apos;)([^\n]*?)\3|([^)"'\s]+))\s*\)"#,
        "i"
    );
    let mut out = Vec::new();
    // byte and unit offset of the end of the last match used
    let (mut last_byte, mut last_unit) = (0usize, 0usize);
    for found in pattern.find_iter(text) {
        let source = found
            .get(1)
            .or(found.get(2))
            .or(found.get(4))
            .or(found.get(5))
            .unwrap_or("");
        if source.is_empty() {
            continue;
        }
        let start = last_unit + utf16_len(&text[last_byte..found.start()]);
        let end = start + utf16_len(found.as_str());
        let quote = if found.get(1).is_some() {
            "\""
        } else if found.get(2).is_some() {
            "'"
        } else {
            found.get(3).unwrap_or("")
        };
        out.push(CssUrlMatch {
            start,
            end,
            source: source.to_owned(),
            quote: quote.to_owned(),
        });
        last_byte = found.end();
        last_unit = end;
    }
    out
}

/// `extractHtmlAssetReferences(html)`: every local source a document still
/// points at: `<img src>` plus CSS `url()`. The asset GC decides what to
/// collect from this set, so a reference form missing here is deleted from
/// disk while the saved text still points at it.
pub fn extract_html_asset_references(html: &str) -> Result<Vec<String>, RegexLimit> {
    let mut sources: Vec<String> = Vec::new();
    for source in extract_html_image_sources(html)? {
        if !source.is_empty() && !sources.contains(&source) {
            sources.push(source);
        }
    }
    for found in scan_css_urls(html) {
        if !sources.contains(&found.source) {
            sources.push(found.source);
        }
    }
    Ok(sources)
}

/// `rewriteImageRanges(markdown, ranges, rewrites)`
fn rewrite_image_ranges(
    markdown: &[u16],
    ranges: &[DestinationRange],
    rewrites: &JsMap<String>,
) -> String {
    let mut cursor = 0usize;
    let mut output: Vec<u16> = Vec::new();
    for range in ranges {
        let Some(replacement) = rewrites.get(&range.source) else {
            continue;
        };
        output.extend_from_slice(&markdown[cursor.min(range.start)..range.start]);
        if range.html_quote == HtmlQuote::Markdown {
            output.extend(replacement.encode_utf16());
        } else {
            output.extend(
                encode_html_attribute_replacement(replacement, range.html_quote).encode_utf16(),
            );
        }
        cursor = range.end;
    }
    if cursor == 0 {
        return text_of(markdown);
    }
    output.extend_from_slice(&markdown[cursor..]);
    text_of(&output)
}

/// `rewriteHtmlImageSources(markdown, rewrites)`
pub fn rewrite_html_image_sources(
    markdown: &str,
    rewrites: &JsMap<String>,
) -> Result<String, RegexLimit> {
    if rewrites.is_empty() {
        return Ok(markdown.to_owned());
    }
    let text = units(markdown);
    Ok(rewrite_image_ranges(
        &text,
        &scan_image_sources(&text)?.ranges,
        rewrites,
    ))
}

/// `rewriteDocumentImageSources(html, rewrites)`: `rewriteHtmlImageSources` for
/// an HTML document: see `extractDocumentImageSources`.
pub fn rewrite_document_image_sources(html: &str, rewrites: &JsMap<String>) -> String {
    if rewrites.is_empty() {
        return html.to_owned();
    }
    let text = units(html);
    rewrite_image_ranges(
        &text,
        &html_image_source_ranges_only(&text).ranges,
        rewrites,
    )
}

// ---------- the siblings, the list and the files ----------

/// `siblingHtmlReferences` / `siblingMarkdownReferences`
fn sibling_references(
    document_path: &str,
    owned_names: &HashSet<String>,
    include_current: bool,
    d: &AssetDialect,
) -> HashSet<String> {
    let mut references: HashSet<String> = HashSet::new();
    let document_dir = dirname(&resolve(&[document_path]));
    let current_key = document_key(document_path);
    let entries = match fs::read_dir(namespaced(&document_dir))
        .and_then(|entries| entries.collect::<io::Result<Vec<_>>>())
    {
        Ok(entries) => entries,
        Err(_) => return owned_names.clone(),
    };
    let mut named: Vec<(String, bool)> = Vec::with_capacity(entries.len());
    for entry in entries {
        named.push((
            entry.file_name().to_string_lossy().into_owned(),
            entry.file_type().is_ok_and(|kind| kind.is_file()),
        ));
    }
    named.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, is_file) in named {
        if !is_file || (!include_current && name == current_key) || !(d.is_sibling_name)(&name) {
            continue;
        }
        let path = join(&[&document_dir, &name]);
        let Ok(info) = stat(&path) else {
            return owned_names.clone();
        };
        if info.len() > 16 * 1024 * 1024 {
            return owned_names.clone();
        }
        let Ok(bytes) = read_file(&path) else {
            return owned_names.clone();
        };
        let text = String::from_utf8_lossy(&bytes);
        let Ok(scan) = scan_image_sources(&units(&text)) else {
            return owned_names.clone();
        };
        if scan.ambiguous_html {
            return owned_names.clone();
        }
        for range in &scan.ranges {
            if let Some(owned) = owned_name_for_source(&range.source)
                && owned_names.contains(&owned)
            {
                references.insert(owned);
            }
        }
        if d.scan_css {
            for found in scan_css_urls(&text) {
                if let Some(owned) = owned_name_for_source(&found.source)
                    && owned_names.contains(&owned)
                {
                    references.insert(owned);
                }
            }
        }
    }
    references
}

/// `new Set([...Object.values(documents).flat(), ...Object.values(pending).flat()])`
fn referenced_names(manifest: &OwnedAssetManifest) -> HashSet<String> {
    manifest
        .documents
        .entries()
        .into_iter()
        .chain(manifest.pending.entries())
        .flat_map(|(_, names)| names.iter().cloned())
        .collect()
}

/// drops `names` from every list of `table` and the lists that come out empty
fn prune_references(table: &mut JsObject<Vec<String>>, should_drop: &dyn Fn(&str) -> bool) {
    for key in keys_of(table) {
        let kept: Vec<String> = table
            .get(&key)
            .map(|names| {
                names
                    .iter()
                    .filter(|name| !should_drop(name))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if kept.is_empty() {
            delete(table, &key);
        } else {
            table.set(key, kept);
        }
    }
}

/// `removeCreatedRecords(documentPath, created)`
fn remove_created_records(
    document_path: &str,
    created: &[OwnedAssetRecord],
    d: &AssetDialect,
) -> Res<()> {
    if created.is_empty() {
        return Ok(());
    }
    let mut admit = |effect: &mut dyn FnMut() -> Res<()>| effect();
    let mut effects = Effects::new(&mut admit);
    let mut session = Session::open(document_path, None, d.kind)?;
    remove_created_records_in(document_path, created, &mut session, &mut effects)
}

fn remove_created_records_in(
    document_path: &str,
    created: &[OwnedAssetRecord],
    session: &mut Session,
    effects: &mut Effects<'_, '_>,
) -> Res<()> {
    if created.is_empty() {
        return Ok(());
    }
    with_manifest_lock(document_path, |manifest_path| {
        let mut manifest = read_manifest_scoped(session, manifest_path)?;
        let created_names: HashSet<&str> =
            created.iter().map(|record| record.name.as_str()).collect();
        let key = document_key(document_path);
        let kept: Vec<String> = manifest
            .pending
            .get(&key)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|name| !created_names.contains(name.as_str()))
            .collect();
        if kept.is_empty() {
            // `manifest.pending[key] = []`, then `delete`
            delete(&mut manifest.pending, &key);
        } else {
            manifest.pending.set(key, kept);
        }
        let referenced = referenced_names(&manifest);
        let mut remove_names: HashSet<String> = HashSet::new();
        for record in created {
            if referenced.contains(&record.name) {
                continue;
            }
            let current = manifest
                .files
                .iter()
                .any(|file| file.name == record.name && file.sha256 == record.sha256);
            if !current {
                continue;
            }
            let removed = session.remove_owned(&record.name, &record.sha256, effects);
            match removed {
                Ok(true) => {
                    remove_names.insert(record.name.clone());
                }
                Ok(false) => session
                    .retained_asset(&record.name, "content or identity changed before rollback"),
                Err(error) => {
                    if error_code(&error) == "ENOENT" {
                        remove_names.insert(record.name.clone());
                    } else {
                        session.retained_asset(&record.name, &error.message);
                    }
                }
            }
        }
        manifest
            .files
            .retain(|file| !remove_names.contains(&file.name));
        prune_references(&mut manifest.documents, &|name| remove_names.contains(name));
        prune_references(&mut manifest.pending, &|name| remove_names.contains(name));
        write_manifest_scoped(session, &manifest, manifest_path, effects)
    })
}

/// `prepareAssetsForSaveAs(sourceDocumentPath, targetDocumentPath, text, imageSources)`
pub fn prepare_assets_for_save_as(
    source_document_path: &str,
    target_document_path: &str,
    text: &str,
    image_sources: &[String],
) -> Res<PreparedSaveAsAssets> {
    prepare_assets_for_save_as_authorized(
        source_document_path,
        target_document_path,
        text,
        image_sources,
        &mut |effect| effect(),
    )
}

pub fn prepare_assets_for_save_as_authorized(
    source_document_path: &str,
    target_document_path: &str,
    text: &str,
    image_sources: &[String],
    admit: &mut AssetAdmission<'_>,
) -> Res<PreparedSaveAsAssets> {
    prepare_assets_for_save_as_authorized_with(
        source_document_path,
        target_document_path,
        text,
        image_sources,
        admit,
        &HTML_DIALECT,
    )
}

pub(crate) fn prepare_assets_for_save_as_authorized_with(
    source_document_path: &str,
    target_document_path: &str,
    text: &str,
    image_sources: &[String],
    admit: &mut AssetAdmission<'_>,
    d: &AssetDialect,
) -> Res<PreparedSaveAsAssets> {
    let mut all_image_sources: Vec<String> = image_sources.to_vec();
    let mut known_sources: HashSet<String> = all_image_sources.iter().cloned().collect();
    for source in (d.extract)(text)? {
        if known_sources.contains(&source) {
            continue;
        }
        known_sources.insert(source.clone());
        all_image_sources.push(source);
    }
    if resolve(&[&dirname(source_document_path)]) == resolve(&[&dirname(target_document_path)]) {
        return Ok(PreparedSaveAsAssets {
            target_document_path: target_document_path.to_owned(),
            text: text.to_owned(),
            image_sources: all_image_sources,
            rewrites: Vec::new(),
            created: Vec::new(),
            ownership: None,
            staging_diagnostics: Vec::new(),
        });
    }
    let pinned_sources =
        effects::capture_sources(source_document_path, &all_image_sources, |source| {
            resolve_safe_relative_image_path(source_document_path, source)
        })?;

    let mut created: Vec<OwnedAssetRecord> = Vec::new();
    let mut rewrites: JsMap<String> = JsMap::new();
    let mut effects = Effects::new(admit);
    let mut session = Session::open(target_document_path, None, d.kind)?;
    session.ensure(&mut effects)?;
    let locked = with_manifest_lock(target_document_path, |manifest_path| {
        let mut manifest = read_manifest_scoped(&mut session, manifest_path)?;
        let mut reserved_names: HashSet<String> = manifest
            .files
            .iter()
            .map(|file| file.name.clone())
            .collect();
        let mut copied_by_real_path: JsMap<String> = JsMap::new();
        for source in &all_image_sources {
            if rewrites.has(source) {
                continue;
            }
            let Some((safe_source, pinned_source)) = pinned_sources.get(source) else {
                continue;
            };
            if let Some(already_copied) = copied_by_real_path.get(safe_source) {
                let already_copied = already_copied.clone();
                rewrites.set(source.clone(), already_copied);
                continue;
            }

            let base = sanitize_asset_name(&basename(safe_source, None));
            let mut copied: Option<OwnedAssetRecord> = None;
            for suffix in 0..100_000 {
                let name = name_with_suffix(&base, suffix);
                if reserved_names.contains(&name) {
                    continue;
                }
                let attempt =
                    session
                        .copy_pinned(pinned_source, &name, &mut effects)
                        .map(|sha256| OwnedAssetRecord {
                            name: name.clone(),
                            sha256,
                        });
                match attempt {
                    Ok(record) => {
                        copied = Some(record);
                        break;
                    }
                    Err(error) => {
                        if error_code(&error) == "EEXIST" {
                            continue;
                        }
                        return Err(error);
                    }
                }
            }
            let Some(copied) = copied else {
                return Err(plain(d.exhausted_error));
            };
            created.push(copied.clone());
            manifest.files.push(copied.clone());
            reserved_names.insert(copied.name.clone());
            let target_key = document_key(target_document_path);
            let current = manifest
                .pending
                .get(&target_key)
                .cloned()
                .unwrap_or_default();
            manifest.pending.set(
                target_key,
                union_sorted(&current, std::slice::from_ref(&copied.name)),
            );
            let authored = format!("assets/{}", copied.name);
            copied_by_real_path.set(safe_source.clone(), authored.clone());
            rewrites.set(source.clone(), authored);
        }
        let rewritten_destinations: HashSet<String> = (d.extract)(&(d.rewrite)(text, &rewrites)?)?
            .into_iter()
            .collect();
        for destination in rewrites.values() {
            if !rewritten_destinations.contains(destination) {
                return Err(plain(format!(
                    "could not safely rewrite a {} image during Save As",
                    d.kind
                )));
            }
        }
        write_manifest_scoped(&mut session, &manifest, manifest_path, &mut effects)
    });
    if let Err(error) = locked {
        for record in &created {
            match session.remove_owned(&record.name, &record.sha256, &mut effects) {
                Ok(true) => {}
                Ok(false) => session.retained_asset(
                    &record.name,
                    "content or identity changed during failed Save As cleanup",
                ),
                Err(cleanup) if cleanup.code == Some("ENOENT") => {}
                Err(cleanup) => session.retained_asset(&record.name, &cleanup.message),
            }
        }
        return effects.finish(Err(session.failure(error)));
    }

    let rewrite_list = rewrites
        .iter()
        .map(|(from, to)| AssetRewrite {
            from: from.to_owned(),
            to: to.clone(),
        })
        .collect();
    Ok(PreparedSaveAsAssets {
        target_document_path: target_document_path.to_owned(),
        text: (d.rewrite)(text, &rewrites)?,
        image_sources: all_image_sources
            .iter()
            .map(|source| {
                rewrites
                    .get(source)
                    .cloned()
                    .unwrap_or_else(|| source.clone())
            })
            .collect(),
        rewrites: rewrite_list,
        created,
        ownership: session.ownership(),
        staging_diagnostics: session.diagnostics(),
    })
}

/// `rollbackPreparedSaveAsAssets(plan)`
pub fn rollback_prepared_save_as_assets(plan: &PreparedSaveAsAssets) -> Res<()> {
    rollback_prepared_save_as_assets_with(plan, &HTML_DIALECT)
}

pub(crate) fn rollback_prepared_save_as_assets_with(
    plan: &PreparedSaveAsAssets,
    d: &AssetDialect,
) -> Res<()> {
    if plan.ownership.is_some() {
        rollback_prepared_save_as_assets_authorized_with(plan, &mut |effect| effect(), d)
    } else {
        remove_created_records(&plan.target_document_path, &plan.created, d)
    }
}

pub fn rollback_prepared_save_as_assets_authorized(
    plan: &PreparedSaveAsAssets,
    admit: &mut AssetAdmission<'_>,
) -> Res<()> {
    rollback_prepared_save_as_assets_authorized_with(plan, admit, &HTML_DIALECT)
}

pub(crate) fn rollback_prepared_save_as_assets_authorized_with(
    plan: &PreparedSaveAsAssets,
    admit: &mut AssetAdmission<'_>,
    d: &AssetDialect,
) -> Res<()> {
    if plan.created.is_empty() {
        return Ok(());
    }
    let ownership = plan
        .ownership
        .as_ref()
        .ok_or_else(|| plain("prepared assets have no native ownership"))?;
    let mut session = Session::open(&plan.target_document_path, Some(ownership), d.kind)?;
    let mut effects = Effects::new(admit);
    let result = remove_created_records_in(
        &plan.target_document_path,
        &plan.created,
        &mut session,
        &mut effects,
    );
    effects
        .finish(result)
        .map_err(|error| session.failure(error))
}

/// `pendingOwnedAssetsForDocument(documentPath)`
pub fn pending_owned_assets_for_document(document_path: &str) -> Vec<String> {
    pending_owned_assets_for_document_with(document_path, &HTML_DIALECT)
}

pub(crate) fn pending_owned_assets_for_document_with(
    document_path: &str,
    d: &AssetDialect,
) -> Vec<String> {
    with_manifest_lock(document_path, |manifest_path| {
        let manifest = read_manifest_unlocked(document_path, manifest_path, d)?;
        Ok(manifest
            .pending
            .get(&document_key(document_path))
            .cloned()
            .unwrap_or_default())
    })
    .unwrap_or_default()
}

/// `resolvePendingOwnedAssets(documentPath, pendingAtOperationStart)`
pub(crate) fn resolve_pending_owned_assets_with(
    document_path: &str,
    pending_at_operation_start: Option<&[String]>,
    admit: &mut AssetAdmission<'_>,
    d: &AssetDialect,
) -> Res<ReconcileResult> {
    let mut effects = Effects::new(admit);
    let mut session = Session::open(document_path, None, d.kind)?;
    let mut result = ReconcileResult::default();
    let locked = with_manifest_lock(document_path, |manifest_path| {
        let mut manifest = read_manifest_scoped(&mut session, manifest_path)?;
        let key = document_key(document_path);
        let current_pending = manifest.pending.get(&key).cloned().unwrap_or_default();
        let requested: &[String] = pending_at_operation_start.unwrap_or(&current_pending);
        let mut pending_names: Vec<String> = Vec::new();
        for name in &current_pending {
            if requested.contains(name) && !pending_names.contains(name) {
                pending_names.push(name.clone());
            }
        }
        if pending_names.is_empty() {
            return Ok(());
        }
        let kept: Vec<String> = current_pending
            .iter()
            .filter(|name| !pending_names.contains(name))
            .cloned()
            .collect();
        if kept.is_empty() {
            delete(&mut manifest.pending, &key);
        } else {
            manifest.pending.set(key, kept);
        }

        if !session.exists() {
            return Ok(());
        };
        let owned_names: HashSet<String> = manifest
            .files
            .iter()
            .map(|record| record.name.clone())
            .collect();
        let mut referenced = referenced_names(&manifest);
        referenced.extend(sibling_references(document_path, &owned_names, true, d));

        let mut relinquished: HashSet<String> = HashSet::new();
        for name in &pending_names {
            let Some(record) = manifest.files.iter().find(|record| &record.name == name) else {
                continue;
            };
            let step = (|| -> Res<()> {
                if !session.owned(name, &record.sha256)? {
                    relinquished.insert(name.clone());
                    result.preserved.push(name.clone());
                    return Ok(());
                }
                if referenced.contains(name) {
                    result.preserved.push(name.clone());
                    return Ok(());
                }
                if !session.remove_owned(name, &record.sha256, &mut effects)? {
                    result.preserved.push(name.clone());
                    return Ok(());
                }
                relinquished.insert(name.clone());
                result.deleted.push(name.clone());
                Ok(())
            })();
            if let Err(error) = step {
                if error_code(&error) == "ENOENT" {
                    relinquished.insert(name.clone());
                } else {
                    result.preserved.push(name.clone());
                    result.errors.push(format!("{name}: {}", error.message));
                }
            }
        }

        manifest
            .files
            .retain(|record| !relinquished.contains(&record.name));
        prune_references(&mut manifest.documents, &|name| relinquished.contains(name));
        prune_references(&mut manifest.pending, &|name| relinquished.contains(name));
        write_manifest_scoped(&mut session, &manifest, manifest_path, &mut effects)
    });
    if let Err(error) = locked {
        result.errors.push(error.message);
    }
    effects
        .finish(Ok(result))
        .map_err(|error| session.failure(error))
}

/// `discardPendingOwnedAssets(documentPath)`: the user explicitly discarded
/// unsaved edits. Remove only this document's pending app-owned files;
/// saved/shared references and changed files survive.
pub fn discard_pending_owned_assets(document_path: &str) -> ReconcileResult {
    discard_pending_owned_assets_authorized(document_path, &mut |effect| effect()).unwrap_or_else(
        |error| ReconcileResult {
            errors: vec![error.message],
            ..ReconcileResult::default()
        },
    )
}

pub fn discard_pending_owned_assets_authorized(
    document_path: &str,
    admit: &mut AssetAdmission<'_>,
) -> Res<ReconcileResult> {
    resolve_pending_owned_assets_with(document_path, None, admit, &HTML_DIALECT)
}

/// `resolveSourcePendingAfterSaveAs(sourceDocumentPath, pendingAtSaveStart)`:
/// Save As moved the editing session to a new path. Resolve only pending files
/// that existed when Save As started; later insertions remain undoable.
pub fn resolve_source_pending_after_save_as(
    source_document_path: &str,
    pending_at_save_start: &[String],
) -> ReconcileResult {
    resolve_source_pending_after_save_as_authorized(
        source_document_path,
        pending_at_save_start,
        &mut |effect| effect(),
    )
    .unwrap_or_else(|error| ReconcileResult {
        errors: vec![error.message],
        ..ReconcileResult::default()
    })
}

pub fn resolve_source_pending_after_save_as_authorized(
    source_document_path: &str,
    pending_at_save_start: &[String],
    admit: &mut AssetAdmission<'_>,
) -> Res<ReconcileResult> {
    resolve_pending_owned_assets_with(
        source_document_path,
        Some(pending_at_save_start),
        admit,
        &HTML_DIALECT,
    )
}

/// `reconcileOwnedAssets(documentPath, imageSources, options)`
pub fn reconcile_owned_assets(
    document_path: &str,
    image_sources: &[String],
    pending_names: Option<&[String]>,
) -> ReconcileResult {
    reconcile_owned_assets_authorized(document_path, image_sources, pending_names, &mut |effect| {
        effect()
    })
    .unwrap_or_else(|error| ReconcileResult {
        errors: vec![error.message],
        ..ReconcileResult::default()
    })
}

pub fn reconcile_owned_assets_authorized(
    document_path: &str,
    image_sources: &[String],
    pending_names: Option<&[String]>,
    admit: &mut AssetAdmission<'_>,
) -> Res<ReconcileResult> {
    reconcile_owned_assets_authorized_with(
        document_path,
        image_sources,
        pending_names,
        admit,
        &HTML_DIALECT,
    )
}

pub(crate) fn reconcile_owned_assets_authorized_with(
    document_path: &str,
    image_sources: &[String],
    pending_names: Option<&[String]>,
    admit: &mut AssetAdmission<'_>,
    d: &AssetDialect,
) -> Res<ReconcileResult> {
    let mut effects = Effects::new(admit);
    let mut session = Session::open(document_path, None, d.kind)?;
    let mut result = ReconcileResult::default();
    let locked = with_manifest_lock(document_path, |manifest_path| {
        let mut manifest = read_manifest_scoped(&mut session, manifest_path)?;
        if !session.exists() {
            return Ok(());
        };

        let mut valid_records: Vec<OwnedAssetRecord> = Vec::new();
        let mut relinquished: HashSet<String> = HashSet::new();
        for record in &manifest.files {
            let checked = session.owned(&record.name, &record.sha256);
            match checked {
                Ok(true) => valid_records.push(record.clone()),
                Ok(false) => {
                    relinquished.insert(record.name.clone());
                    result.preserved.push(record.name.clone());
                }
                Err(error) => {
                    if error_code(&error) != "ENOENT" {
                        relinquished.insert(record.name.clone());
                        result.preserved.push(record.name.clone());
                        result
                            .errors
                            .push(format!("{}: {}", record.name, error.message));
                    }
                }
            }
        }
        manifest.files = valid_records.clone();

        let owned_names: HashSet<String> = valid_records
            .iter()
            .map(|record| record.name.clone())
            .collect();
        let keep = |name: &str| owned_names.contains(name) && !relinquished.contains(name);
        prune_references(&mut manifest.documents, &|name| !keep(name));
        prune_references(&mut manifest.pending, &|name| !keep(name));

        let mut current_references: Vec<String> = Vec::new();
        for source in image_sources {
            if let Some(name) = owned_name_for_source(source)
                && owned_names.contains(&name)
                && !current_references.contains(&name)
            {
                current_references.push(name);
            }
        }
        let key = document_key(document_path);
        if !current_references.is_empty() {
            sort_names(&mut current_references);
            manifest.documents.set(key.clone(), current_references);
        } else {
            delete(&mut manifest.documents, &key);
        }
        let pending_to_resolve: Vec<String> = match pending_names {
            Some(names) => names.to_vec(),
            None => manifest.pending.get(&key).cloned().unwrap_or_default(),
        };
        let kept: Vec<String> = manifest
            .pending
            .get(&key)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|name| !pending_to_resolve.contains(name))
            .collect();
        if kept.is_empty() {
            delete(&mut manifest.pending, &key);
        } else {
            manifest.pending.set(key, kept);
        }

        let mut referenced = referenced_names(&manifest);
        referenced.extend(sibling_references(document_path, &owned_names, false, d));
        let mut deleted: HashSet<String> = HashSet::new();
        for record in &valid_records {
            if referenced.contains(&record.name) {
                continue;
            }
            let step = session.remove_owned(&record.name, &record.sha256, &mut effects);
            match step {
                Ok(true) => {
                    deleted.insert(record.name.clone());
                    result.deleted.push(record.name.clone());
                }
                Ok(false) => result.preserved.push(record.name.clone()),
                Err(error) => {
                    if error_code(&error) == "ENOENT" {
                        deleted.insert(record.name.clone());
                    } else {
                        result
                            .errors
                            .push(format!("{}: {}", record.name, error.message));
                    }
                }
            }
        }
        manifest
            .files
            .retain(|record| !deleted.contains(&record.name));
        prune_references(&mut manifest.documents, &|name| deleted.contains(name));
        prune_references(&mut manifest.pending, &|name| deleted.contains(name));
        if let Err(error) =
            write_manifest_scoped(&mut session, &manifest, manifest_path, &mut effects)
        {
            result.errors.push(error.message);
        }
        Ok(())
    });
    if let Err(error) = locked {
        result.errors.push(error.message);
    }
    effects
        .finish(Ok(result))
        .map_err(|error| session.failure(error))
}

/// `renameOwnedAssetDocument(oldDocumentPath, newDocumentPath)`
pub fn rename_owned_asset_document(old_document_path: &str, new_document_path: &str) -> Res<()> {
    rename_owned_asset_document_authorized(old_document_path, new_document_path, &mut |effect| {
        effect()
    })
}

pub fn rename_owned_asset_document_authorized(
    old_document_path: &str,
    new_document_path: &str,
    admit: &mut AssetAdmission<'_>,
) -> Res<()> {
    rename_owned_asset_document_authorized_with(
        old_document_path,
        new_document_path,
        admit,
        &HTML_DIALECT,
    )
}

pub(crate) fn rename_owned_asset_document_authorized_with(
    old_document_path: &str,
    new_document_path: &str,
    admit: &mut AssetAdmission<'_>,
    d: &AssetDialect,
) -> Res<()> {
    if resolve(&[&dirname(old_document_path)]) != resolve(&[&dirname(new_document_path)]) {
        return Ok(());
    }
    let mut effects = Effects::new(admit);
    let mut session = Session::open(new_document_path, None, d.kind)?;
    let result = with_manifest_lock(new_document_path, |manifest_path| {
        let mut manifest = read_manifest_scoped(&mut session, manifest_path)?;
        let old_key = document_key(old_document_path);
        let new_key = document_key(new_document_path);
        let old_references = manifest.documents.get(&old_key).cloned();
        let old_pending = manifest.pending.get(&old_key).cloned();
        if (old_references.is_none() && old_pending.is_none()) || old_key == new_key {
            return Ok(());
        }
        if let Some(old_references) = old_references {
            let current = manifest
                .documents
                .get(&new_key)
                .cloned()
                .unwrap_or_default();
            manifest
                .documents
                .set(new_key.clone(), union_sorted(&current, &old_references));
            delete(&mut manifest.documents, &old_key);
        }
        if let Some(old_pending) = old_pending {
            let current = manifest.pending.get(&new_key).cloned().unwrap_or_default();
            manifest
                .pending
                .set(new_key.clone(), union_sorted(&current, &old_pending));
            delete(&mut manifest.pending, &old_key);
        }
        write_manifest_scoped(&mut session, &manifest, manifest_path, &mut effects)
    });
    effects
        .finish(result)
        .map_err(|error| session.failure(error))
}

/// `readOwnedAssetManifest(documentPath)`
pub fn read_owned_asset_manifest(document_path: &str) -> Option<OwnedAssetManifest> {
    read_owned_asset_manifest_with(document_path, &HTML_DIALECT)
}

pub(crate) fn read_owned_asset_manifest_with(
    document_path: &str,
    d: &AssetDialect,
) -> Option<OwnedAssetManifest> {
    let assets_dir = existing_assets_dir(document_path, d).ok()??;
    read_manifest_unlocked(document_path, &manifest_path_in(&assets_dir), d).ok()
}
