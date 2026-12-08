//! `apps/markdown/src/main/asset-lifecycle.ts`: the pictures a document owns
//! in its `assets/` folder, and the manifest that says which are the app's.
//!
//! Delegates the shared manifest/asset lifecycle engine to `html::asset_lifecycle`
//! parameterized with the Markdown dialect.

use jscompat::js_regex;
use jscompat::node_path::host::{SEP, resolve};

pub use super::asset_scan::{extract_markdown_image_sources, rewrite_markdown_image_sources};
use crate::html::asset_lifecycle::effects::AssetAdmission;
use crate::html::asset_lifecycle::{self as shared, AssetDialect};
pub use crate::html::asset_lifecycle::{
    ASSET_MANIFEST_FILENAME, AssetRewrite, OwnedAssetManifest, OwnedAssetRecord,
    PreparedAssetOwnership, PreparedSaveAsAssets, ReconcileResult, is_in_doc_dir,
    resolve_safe_relative_image_path,
};
use crate::node_fs::{NodeError, realpath, stat};

type R<T> = Result<T, NodeError>;

const MARKDOWN_DIALECT: AssetDialect = AssetDialect {
    kind: "markdown",
    dir_error: "markdown assets path must be a real directory",
    exhausted_error: "markdown asset name space exhausted",
    scan_css: false,
    is_sibling_name: |name| js_regex!(r"\.(?:md|markdown)$", "i").test(name),
    extract: extract_markdown_image_sources,
    rewrite: rewrite_markdown_image_sources,
};

fn or_error(result: R<ReconcileResult>) -> ReconcileResult {
    result.unwrap_or_else(|error| ReconcileResult {
        errors: vec![error.message],
        ..ReconcileResult::default()
    })
}

/// `copyImageIntoOwnedAssets(documentPath, sourcePath)`
pub fn copy_image_into_owned_assets(document_path: &str, source_path: &str) -> R<String> {
    shared::copy_image_into_owned_assets_with(document_path, source_path, &MARKDOWN_DIALECT)
}

/// `writeImageIntoOwnedAssets(documentPath, preferredName, bytes)`
pub fn write_image_into_owned_assets(
    document_path: &str,
    preferred_name: &str,
    bytes: &[u8],
) -> R<String> {
    shared::write_image_into_owned_assets_with(
        document_path,
        preferred_name,
        bytes,
        &MARKDOWN_DIALECT,
    )
}

/// `resolveSafeVaultImagePath(root, target)`
pub fn resolve_safe_vault_image_path(root: &str, target: &str) -> Option<String> {
    let vault_root = resolve(&[root]);
    if !is_in_doc_dir(target, &vault_root, SEP) {
        return None;
    }
    let real_root = realpath(&vault_root).ok()?;
    let real_candidate = realpath(target).ok()?;
    let info = stat(target).ok()?;
    if !info.is_file() || !is_in_doc_dir(&real_candidate, &real_root, SEP) {
        return None;
    }
    Some(real_candidate)
}

/// `prepareAssetsForSaveAs(sourceDocumentPath, targetDocumentPath, text, imageSources)`
pub fn prepare_assets_for_save_as(
    source_document_path: &str,
    target_document_path: &str,
    text: &str,
    image_sources: &[String],
) -> R<PreparedSaveAsAssets> {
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
) -> R<PreparedSaveAsAssets> {
    shared::prepare_assets_for_save_as_authorized_with(
        source_document_path,
        target_document_path,
        text,
        image_sources,
        admit,
        &MARKDOWN_DIALECT,
    )
}

/// `rollbackPreparedSaveAsAssets(plan)`
pub fn rollback_prepared_save_as_assets(plan: &PreparedSaveAsAssets) -> R<()> {
    shared::rollback_prepared_save_as_assets_with(plan, &MARKDOWN_DIALECT)
}

pub fn rollback_prepared_save_as_assets_authorized(
    plan: &PreparedSaveAsAssets,
    admit: &mut AssetAdmission<'_>,
) -> R<()> {
    shared::rollback_prepared_save_as_assets_authorized_with(plan, admit, &MARKDOWN_DIALECT)
}

/// `pendingOwnedAssetsForDocument(documentPath)`
pub fn pending_owned_assets_for_document(document_path: &str) -> Vec<String> {
    shared::pending_owned_assets_for_document_with(document_path, &MARKDOWN_DIALECT)
}

/// `discardPendingOwnedAssets(documentPath)`
pub fn discard_pending_owned_assets(document_path: &str) -> ReconcileResult {
    or_error(discard_pending_owned_assets_authorized(
        document_path,
        &mut |effect| effect(),
    ))
}

pub fn discard_pending_owned_assets_authorized(
    document_path: &str,
    admit: &mut AssetAdmission<'_>,
) -> R<ReconcileResult> {
    shared::resolve_pending_owned_assets_with(document_path, None, admit, &MARKDOWN_DIALECT)
}

/// `resolveSourcePendingAfterSaveAs(sourceDocumentPath, pendingAtSaveStart)`
pub fn resolve_source_pending_after_save_as(
    source_document_path: &str,
    pending_at_save_start: &[String],
) -> ReconcileResult {
    or_error(resolve_source_pending_after_save_as_authorized(
        source_document_path,
        pending_at_save_start,
        &mut |effect| effect(),
    ))
}

pub fn resolve_source_pending_after_save_as_authorized(
    source_document_path: &str,
    pending_at_save_start: &[String],
    admit: &mut AssetAdmission<'_>,
) -> R<ReconcileResult> {
    shared::resolve_pending_owned_assets_with(
        source_document_path,
        Some(pending_at_save_start),
        admit,
        &MARKDOWN_DIALECT,
    )
}

/// `reconcileOwnedAssets(documentPath, imageSources, { pendingNames })`
pub fn reconcile_owned_assets(
    document_path: &str,
    image_sources: &[String],
    pending_names: Option<&[String]>,
) -> ReconcileResult {
    or_error(reconcile_owned_assets_authorized(
        document_path,
        image_sources,
        pending_names,
        &mut |effect| effect(),
    ))
}

pub fn reconcile_owned_assets_authorized(
    document_path: &str,
    image_sources: &[String],
    pending_names: Option<&[String]>,
    admit: &mut AssetAdmission<'_>,
) -> R<ReconcileResult> {
    shared::reconcile_owned_assets_authorized_with(
        document_path,
        image_sources,
        pending_names,
        admit,
        &MARKDOWN_DIALECT,
    )
}

/// `renameOwnedAssetDocument(oldDocumentPath, newDocumentPath)`
pub fn rename_owned_asset_document(old_document_path: &str, new_document_path: &str) -> R<()> {
    rename_owned_asset_document_authorized(old_document_path, new_document_path, &mut |effect| {
        effect()
    })
}

pub fn rename_owned_asset_document_authorized(
    old_document_path: &str,
    new_document_path: &str,
    admit: &mut AssetAdmission<'_>,
) -> R<()> {
    shared::rename_owned_asset_document_authorized_with(
        old_document_path,
        new_document_path,
        admit,
        &MARKDOWN_DIALECT,
    )
}

/// `readOwnedAssetManifest(documentPath)`: `None` is `null`
pub fn read_owned_asset_manifest(document_path: &str) -> Option<OwnedAssetManifest> {
    shared::read_owned_asset_manifest_with(document_path, &MARKDOWN_DIALECT)
}
