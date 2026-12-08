//! File preparation, save-target resolution, plain writes, and owned publication
//! shared between the HTML and Markdown editors.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use jscompat::node_path::host::{basename, dirname, extname, join, resolve};
use jscompat::{JsObject, JsonValue};
use main_core::node_fs::NodeError;
use main_core::packages::electron_utils::{
    atomic_write::{atomic_write_file, atomic_write_file_authorized},
    recovery_store::RecoveryIdentity,
    save_conflict::{SaveDiskState, record_disk_state},
};
use main_core::{html::asset_lifecycle as html, markdown::asset_lifecycle as markdown};
use shell_contract::IpcValue;
use shell_contract::hosts::SavedFile;

use super::*;

pub(crate) struct Input {
    pub html: bool,
    pub view: ViewId,
    pub text: String,
    pub image_sources: Vec<String>,
    pub current: Option<String>,
    pub target: String,
    pub placed: bool,
    pub save_as: bool,
    pub pending: Vec<String>,
}

struct Prepared {
    text: String,
    image_sources: Vec<String>,
    created_names: Vec<String>,
    rewrites: Vec<(String, String)>,
    raw: PreparedRaw,
}

enum PreparedRaw {
    Html(html::PreparedSaveAsAssets),
    Markdown(markdown::PreparedSaveAsAssets),
}

impl Prepared {
    fn from_html(p: html::PreparedSaveAsAssets) -> Self {
        Self {
            text: p.text.clone(),
            image_sources: p.image_sources.clone(),
            created_names: p.created.iter().map(|r| r.name.clone()).collect(),
            rewrites: p
                .rewrites
                .iter()
                .map(|r| (r.from.clone(), r.to.clone()))
                .collect(),
            raw: PreparedRaw::Html(p),
        }
    }

    fn from_markdown(p: markdown::PreparedSaveAsAssets) -> Self {
        Self {
            text: p.text.clone(),
            image_sources: p.image_sources.clone(),
            created_names: p.created.iter().map(|r| r.name.clone()).collect(),
            rewrites: p
                .rewrites
                .iter()
                .map(|r| (r.from.clone(), r.to.clone()))
                .collect(),
            raw: PreparedRaw::Markdown(p),
        }
    }

    fn diagnostics(&self) -> &[String] {
        match &self.raw {
            PreparedRaw::Html(p) => &p.staging_diagnostics,
            PreparedRaw::Markdown(p) => &p.staging_diagnostics,
        }
    }
}

pub(crate) struct Committed {
    input: Input,
    prepared: Option<Prepared>,
    sources: Vec<String>,
    pending: Vec<String>,
    pub disk: Option<SaveDiskState>,
}

pub(crate) fn admit(
    request: &OwnedSave,
    effect: &mut dyn FnMut() -> Result<(), NodeError>,
) -> Result<(), NodeError> {
    let mut result = None;
    request
        .admit(&mut || {
            result = Some(effect());
            Ok(())
        })
        .map_err(|message| NodeError {
            code: None,
            message,
        })?;
    result.unwrap_or_else(|| {
        Err(NodeError {
            code: None,
            message: "file effect was not admitted".into(),
        })
    })
}

fn tag(is_html: bool) -> &'static str {
    if is_html { "html" } else { "markdown" }
}

fn extract_refs(is_html: bool, text: &str) -> Result<Vec<String>, String> {
    if is_html {
        html::extract_html_asset_references(text).map_err(|e| format!("{e:?}"))
    } else {
        markdown::extract_markdown_image_sources(text).map_err(|e| e.message)
    }
}

fn merge_refs(is_html: bool, text: &str, image_sources: &mut Vec<String>) -> Result<(), String> {
    for source in extract_refs(is_html, text)? {
        if !image_sources.contains(&source) {
            image_sources.push(source);
        }
    }
    Ok(())
}

fn rewrites_reply(is_html: bool, target: &str, prepared: Option<Prepared>) -> IpcValue {
    let Some(p) = prepared.filter(|p| !p.rewrites.is_empty()) else {
        return saved_at(target);
    };
    let mut entries = vec![
        ("ok".into(), true.into_ipc()),
        ("path".into(), target.into_ipc()),
        (
            "imageRewrites".into(),
            IpcValue::Array(
                p.rewrites
                    .into_iter()
                    .map(|(from, to)| obj([("from", from.into_ipc()), ("to", to.into_ipc())]))
                    .collect(),
            ),
        ),
    ];
    if !is_html {
        entries.push(("writtenText".into(), p.text.into_ipc()));
    }
    IpcValue::Object(entries)
}

impl Committed {
    pub(crate) fn commit(mut input: Input, request: &OwnedSave) -> Result<Self, String> {
        request.check_target(Path::new(&input.target))?;
        merge_refs(input.html, &input.text, &mut input.image_sources)?;
        let prepared = match &input.current {
            Some(current)
                if resolve(&[&dirname(current)]) != resolve(&[&dirname(&input.target)]) =>
            {
                let mut gate =
                    |effect: &mut dyn FnMut() -> Result<(), NodeError>| admit(request, effect);
                Some(if input.html {
                    Prepared::from_html(
                        html::prepare_assets_for_save_as_authorized(
                            current,
                            &input.target,
                            &input.text,
                            &input.image_sources,
                            &mut gate,
                        )
                        .map_err(|e| e.message)?,
                    )
                } else {
                    Prepared::from_markdown(
                        markdown::prepare_assets_for_save_as_authorized(
                            current,
                            &input.target,
                            &input.text,
                            &input.image_sources,
                            &mut gate,
                        )
                        .map_err(|e| e.message)?,
                    )
                })
            }
            _ => None,
        };
        if let Some(p) = &prepared
            && !p.diagnostics().is_empty()
        {
            eprintln!(
                "[{}] asset staging cleanup diagnostics: {:?}",
                tag(input.html),
                p.diagnostics()
            );
        }
        let (text, sources) = match &prepared {
            Some(p) => (p.text.as_str(), p.image_sources.clone()),
            None => (input.text.as_str(), input.image_sources.clone()),
        };
        if !input.placed
            && let Err(error) =
                atomic_write_file_authorized(&input.target, text.as_bytes(), &mut |effect| {
                    admit(request, &mut || {
                        effect();
                        Ok(())
                    })
                })
        {
            let mut gate =
                |effect: &mut dyn FnMut() -> Result<(), NodeError>| admit(request, effect);
            let rollback = match prepared.as_ref().map(|p| &p.raw) {
                Some(PreparedRaw::Html(p)) => {
                    html::rollback_prepared_save_as_assets_authorized(p, &mut gate)
                }
                Some(PreparedRaw::Markdown(p)) => {
                    markdown::rollback_prepared_save_as_assets_authorized(p, &mut gate)
                }
                None => Ok(()),
            };
            if let Err(err) = rollback {
                eprintln!(
                    "[{}] prepared asset rollback incomplete: {}",
                    tag(input.html),
                    err.message
                );
            }
            return Err(error.message);
        }
        let pending = match &prepared {
            Some(p) => p.created_names.clone(),
            None if input
                .current
                .as_ref()
                .is_some_and(|p| resolve(&[p]) == resolve(&[&input.target])) =>
            {
                input.pending.clone()
            }
            None => Vec::new(),
        };
        let disk = record_disk_state(&input.target);
        Ok(Self {
            input,
            prepared,
            sources,
            pending,
            disk,
        })
    }

    pub(crate) fn reconcile(self, request: &OwnedSave) -> Result<IpcValue, String> {
        let input = &self.input;
        let mut gate = |effect: &mut dyn FnMut() -> Result<(), NodeError>| admit(request, effect);
        let errors = if input.html {
            html::reconcile_owned_assets_authorized(
                &input.target,
                &self.sources,
                Some(&self.pending),
                &mut gate,
            )
            .map_err(|e| e.message)?
            .errors
        } else {
            markdown::reconcile_owned_assets_authorized(
                &input.target,
                &self.sources,
                Some(&self.pending),
                &mut gate,
            )
            .map_err(|e| e.message)?
            .errors
        };
        if !errors.is_empty() {
            eprintln!(
                "[{}] asset reconciliation incomplete: {errors:?}",
                tag(input.html)
            );
        }
        if input.save_as
            && let Some(current) = input
                .current
                .as_ref()
                .filter(|p| resolve(&[p]) != resolve(&[&input.target]))
        {
            let errors = if input.html {
                html::resolve_source_pending_after_save_as_authorized(
                    current,
                    &input.pending,
                    &mut gate,
                )
                .map_err(|e| e.message)?
                .errors
            } else {
                markdown::resolve_source_pending_after_save_as_authorized(
                    current,
                    &input.pending,
                    &mut gate,
                )
                .map_err(|e| e.message)?
                .errors
            };
            if !errors.is_empty() {
                eprintln!(
                    "[{}] source asset reconciliation incomplete: {errors:?}",
                    tag(input.html)
                );
            }
        }
        Ok(rewrites_reply(input.html, &input.target, self.prepared))
    }
}

/// Shared non-owned save-to-disk + asset reconciliation for HTML and Markdown.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_save_plain(
    is_html: bool,
    docs: &TextDocs,
    view: ViewId,
    text: &str,
    mut image_sources: Vec<String>,
    current: &Option<String>,
    target: &str,
    placed: bool,
    save_as: bool,
    pending_at_request: &[String],
    recovery_before: Option<&RecoveryIdentity>,
    on_file_saved: impl FnOnce(&Path),
) -> IpcValue {
    if let Err(e) = merge_refs(is_html, text, &mut image_sources) {
        return failure(e);
    }
    let prepared = match current {
        Some(current) if resolve(&[&dirname(current)]) != resolve(&[&dirname(target)]) => {
            let res = if is_html {
                html::prepare_assets_for_save_as(current, target, text, &image_sources)
                    .map(Prepared::from_html)
            } else {
                markdown::prepare_assets_for_save_as(current, target, text, &image_sources)
                    .map(Prepared::from_markdown)
            };
            match res {
                Ok(p) => Some(p),
                Err(e) => return failure(e.message),
            }
        }
        _ => None,
    };
    let text_to_write = prepared.as_ref().map_or(text, |p| p.text.as_str());
    let saved_sources = prepared
        .as_ref()
        .map_or_else(|| image_sources.clone(), |p| p.image_sources.clone());
    if !placed && let Err(error) = atomic_write_file(target, text_to_write.as_bytes()) {
        match prepared.as_ref().map(|p| &p.raw) {
            Some(PreparedRaw::Html(p)) => {
                let _ = html::rollback_prepared_save_as_assets(p);
            }
            Some(PreparedRaw::Markdown(p)) => {
                let _ = markdown::rollback_prepared_save_as_assets(p);
            }
            None => {}
        }
        return failure(error.message);
    }
    docs.saved_to(view, current.as_deref(), target, recovery_before);
    let pending_names: Vec<String> = match (&prepared, current) {
        (Some(p), _) => p.created_names.clone(),
        (None, Some(current)) if resolve(&[current]) == resolve(&[target]) => {
            pending_at_request.to_vec()
        }
        _ => Vec::new(),
    };
    let errors = if is_html {
        html::reconcile_owned_assets(target, &saved_sources, Some(&pending_names)).errors
    } else {
        markdown::reconcile_owned_assets(target, &saved_sources, Some(&pending_names)).errors
    };
    if !errors.is_empty() {
        eprintln!(
            "[{}] asset reconciliation incomplete: {errors:?}",
            tag(is_html)
        );
    }
    if save_as
        && let Some(current) = current
        && resolve(&[current]) != resolve(&[target])
    {
        let errors = if is_html {
            html::resolve_source_pending_after_save_as(current, pending_at_request).errors
        } else {
            markdown::resolve_source_pending_after_save_as(current, pending_at_request).errors
        };
        if !errors.is_empty() {
            eprintln!(
                "[{}] source asset reconciliation incomplete: {errors:?}",
                tag(is_html)
            );
        }
    }
    if current.as_deref() != Some(target) {
        on_file_saved(Path::new(target));
    }
    rewrites_reply(is_html, target, prepared)
}

/// Result of resolving a save target across HTML and Markdown.
pub(crate) enum ResolvedSaveTarget {
    Picked(Option<String>),
    DefaultDirectory,
    Dialog(JsObject<JsonValue>),
}

/// Format-specific dialog configuration for [`resolve_save_target`].
pub(crate) struct SaveDialogSpec {
    pub default_ext: &'static str,
    pub offer_exports: bool,
    pub append_ext_when_bare: bool,
    pub strip_ext: fn(&str) -> String,
    pub dialog_title: String,
    pub filters: Vec<(String, Vec<&'static str>)>,
}

/// Shared `resolveSaveTarget` implementation for HTML and Markdown.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_save_target(
    docs: &TextDocs,
    new_doc_dir: impl FnOnce() -> Option<PathBuf>,
    view: ViewId,
    save_as: bool,
    suggested: Option<&str>,
    default_name: Option<&str>,
    owned: Option<&OwnedSave>,
    spec: SaveDialogSpec,
) -> Result<ResolvedSaveTarget, shell_contract::IpcError> {
    let current = docs.save_path(view);
    if !save_as && let Some(current) = &current {
        return Ok(ResolvedSaveTarget::Picked(Some(current.clone())));
    }
    let ext = spec.default_ext;
    if !save_as
        && current.is_none()
        && let Some(suggested) = suggested
    {
        let base = file_name_base(suggested);
        if !base.is_empty() {
            let dir = match owned {
                Some(owner) => match owner.default_directory() {
                    Some(path) => path.to_owned(),
                    None => return Ok(ResolvedSaveTarget::DefaultDirectory),
                },
                None => docs.default_save_dir()?,
            };
            let mut target = join(&[&dir, &format!("{base}{ext}")]);
            let mut n = 1;
            while Path::new(&target).exists() {
                target = join(&[&dir, &format!("{base}-{n}{ext}")]);
                n += 1;
            }
            return Ok(ResolvedSaveTarget::Picked(Some(target)));
        }
    }
    let lang = docs.lang();
    let recovered = if current.is_some() {
        None
    } else {
        docs.recovery().save_as_default_path(view)
    };
    let folder = match (&current, &recovered) {
        (Some(current), _) => dirname(current),
        (None, Some(recovered)) => dirname(recovered),
        (None, None) => match new_doc_dir() {
            Some(dir) => dir.to_string_lossy().into_owned(),
            None => match owned {
                Some(owner) => match owner.default_directory() {
                    Some(path) => path.to_owned(),
                    None => return Ok(ResolvedSaveTarget::DefaultDirectory),
                },
                None => docs.default_save_dir()?,
            },
        },
    };
    let proposed = default_name.map(file_name_base).unwrap_or_default();
    let default_path = if !proposed.is_empty() {
        let chosen_ext = current.as_deref().map_or_else(|| ext.to_owned(), extname);
        join(&[&folder, &format!("{proposed}{chosen_ext}")])
    } else if let Some(current) = &current {
        join(&[&dirname(current), &basename(current, None)])
    } else {
        recovered.unwrap_or_else(|| {
            join(&[
                &folder,
                &format!("{}{ext}", tr(&lang, "Untitled", "제목 없음")),
            ])
        })
    };
    let suggested_path = if spec.offer_exports {
        (spec.strip_ext)(&default_path)
    } else {
        default_path
    };
    let options = dialog_options(
        Some(spec.dialog_title),
        Some(suggested_path),
        &spec.filters,
        &[],
    );
    if owned.is_some() {
        return Ok(ResolvedSaveTarget::Dialog(options));
    }
    let picked = docs.save_dialog(view, options, None);
    Ok(ResolvedSaveTarget::Picked(picked.map(|p| {
        if spec.append_ext_when_bare && extname(&p).is_empty() {
            format!("{p}{ext}")
        } else {
            p
        }
    })))
}

/// Shared owned write + `file_saved_owned`/`file_saved_native` handoff for HTML and Markdown.
pub(crate) fn commit_owned_save(
    docs: &Rc<TextDocs>,
    input: Input,
    recovery_before: Option<RecoveryIdentity>,
    owner: OwnedSave,
    notify_saved: impl FnOnce(
        SaveAuthority,
        Option<shell_contract::ipc::NativeSaveDestination>,
        Vec<shell_contract::ipc::NativeRequestOwner>,
        Vec<shell_contract::runtime::CancelToken>,
        shell_contract::runtime::CancelToken,
        shell_contract::runtime::CancelToken,
        shell_contract::hosts::OwnedEffectsHost,
        shell_contract::ipc::NativeRequestOwner,
        PathBuf,
        Box<dyn FnOnce(Result<SavedFile<PathBuf>, String>)>,
    ) + 'static,
    done: Box<dyn FnOnce(IpcValue)>,
) {
    let view = input.view;
    let target = input.target.clone();
    let changed = input.current.as_deref() != Some(target.as_str());
    let finish = owner.clone();
    let acknowledged = Rc::clone(docs);
    docs.write_owned(input, recovery_before, owner, move |result| {
        let result = match result {
            Ok(result) => result,
            Err(error) => return done(failure(error)),
        };
        if !changed {
            return done(result);
        }
        let selected = match finish.native_destination() {
            Ok(selected) => selected,
            Err(error) => return done(failure(error)),
        };
        let authority = finish.authority().clone();
        let participants = finish.captured_participants();
        let additional = finish.callback_cancels();
        let cancel = finish.cancel();
        let pending = finish.pending();
        let effects = finish.effects().clone();
        let destination = finish.destination().clone();
        let callback: Box<dyn FnOnce(Result<SavedFile<PathBuf>, String>)> =
            Box::new(move |saved| match saved {
                Err(error) => done(failure(error)),
                Ok(saved) => {
                    acknowledged.finish_saved_owned(view, saved, &finish, move |published| {
                        match published {
                            Err(error) => done(failure(error)),
                            Ok(path) => {
                                let mut result = result;
                                if let IpcValue::Object(entries) = &mut result
                                    && let Some((_, value)) =
                                        entries.iter_mut().find(|(key, _)| key == "path")
                                {
                                    *value = path.to_string_lossy().into_owned().into_ipc();
                                }
                                done(result)
                            }
                        }
                    })
                }
            });
        notify_saved(
            authority,
            selected,
            participants,
            additional,
            cancel,
            pending,
            effects,
            destination,
            target.into(),
            callback,
        );
    });
}
