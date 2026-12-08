use super::{
    Completion, DIAGRAM_CHECKING, DIAGRAM_WAITERS, DiagramCheckGuard, Done, Step, TabsState,
    document_kind, editor_request_for_path, native_open_surface, surface_for_kind,
    to_closure_binding,
};
use crate::tabs::{
    activation::TabActivationAuthority,
    host::{EditorSeedRollbackStore, NativeBrowserRegistration},
};
use main_core::shell::split_layout::SplitDropIntent;
use main_core::shell::tab_manager::{EditorOpen, OpenDocsOptions, TabKind};
use shell_contract::{
    Surface, ViewId,
    hosts::OwnedEffectsHost,
    ipc::{
        NativeBrowserOwner, NativeClosureReceipt, NativeClosureReservation, NativeEditorCommand,
        NativeInvocationOperation, NativeInvocationSelection, NativeRequestOwner,
    },
    runtime::{CancelToken, RendererGeneration},
};
use std::path::PathBuf;
use std::rc::Rc;

/// An opened imported-PDF Hangul tab with the native closure watch of that exact view.
pub type HwpCopyReady = main_core::shell::tab_manager::ViewCreationReady<
    (ViewId, RendererGeneration),
    NativeClosureReceipt,
    NativeClosureReservation,
>;

fn blank_docs_open() -> EditorOpen {
    EditorOpen::Docs {
        path: None,
        options: Some(OpenDocsOptions {
            new_blank: true,
            ai_content: None,
        }),
    }
}

impl TabsState {
    fn capture_view_owner(
        &self,
        effects: &OwnedEffectsHost,
        view: ViewId,
        no_gen: &'static str,
        no_owner: &'static str,
    ) -> Result<NativeRequestOwner, String> {
        let generation = self
            .services
            .views
            .renderer_generation(view)
            .ok_or(no_gen)?;
        effects
            .capture_owner(view, &generation)
            .map_err(|_| no_owner.into())
    }

    fn issue_and_open_native(
        &self,
        expected: NativeEditorCommand,
        request: EditorOpen,
        on_done: impl FnOnce(Result<super::Opened, String>) + 'static,
    ) {
        let cancel = CancelToken::default();
        let operation = match self
            .hooks
            .issue_native_command(expected.clone(), cancel.clone())
        {
            Ok(operation) => operation,
            Err(error) => return on_done(Err(error)),
        };
        self.open_native_editor(
            request,
            operation,
            expected,
            Box::new(move |result| {
                drop(cancel);
                on_done(result);
            }),
        );
    }

    pub fn route_document_path_native(
        &self,
        path: String,
        operation: NativeInvocationOperation,
        done: Box<dyn FnOnce(Result<bool, String>)>,
    ) {
        let expected = NativeEditorCommand::OpenFile {
            surface: native_open_surface(&path),
            path: PathBuf::from(&path),
        };
        if !operation.is_root_native_command()
            || operation.selection() != &NativeInvocationSelection::NativeCommand(expected.clone())
        {
            return done(Err(
                "The native open command does not match its selected path".into(),
            ));
        }
        self.route_native_selected(path, operation, expected, None, done);
    }

    /// `tabManager.openSheetsTab(backing)` of a new sheet: its temp workbook opens in a tab of
    /// its own under the native `OpenFile` command and gets no recent-file entry, since there is
    /// no user-visible file until it is saved. `done` runs once.
    pub(crate) fn open_new_sheet_native(
        &self,
        backing: String,
        done: Box<dyn FnOnce(Result<bool, String>)>,
    ) {
        let expected = NativeEditorCommand::OpenFile {
            surface: native_open_surface(&backing),
            path: PathBuf::from(&backing),
        };
        let Some(request) = editor_request_for_path(TabKind::Sheets, &backing) else {
            return done(Ok(false));
        };
        self.issue_and_open_native(expected, request, move |r| done(r.map(|_| true)));
    }

    fn route_native_selected(
        &self,
        path: String,
        operation: NativeInvocationOperation,
        expected: NativeEditorCommand,
        diagram: Option<DiagramCheckGuard>,
        done: Box<dyn FnOnce(Result<bool, String>)>,
    ) {
        let cancel = operation.cancel().clone();
        let effects = match self.owned_effects("Native command effects are unavailable") {
            Ok(effects) => effects,
            Err(error) => return done(Err(error)),
        };
        if let Err(error) = effects.with_native_command_preparation_effect(
            &operation,
            &expected,
            &[],
            &cancel,
            &cancel,
            &mut || Ok(()),
        ) {
            return done(Err(error));
        }
        if !std::path::Path::new(&path).exists() {
            return done(Ok(false));
        }
        let detached = {
            let mut state = self.inner.borrow_mut();
            let crate::tabs::state::Inner {
                detached, bridge, ..
            } = &mut *state;
            detached.find_detached_tab_by_path(bridge, &path)
        };
        if let Some(detached) = detached {
            let target = match self.capture_view_owner(
                &effects,
                detached.view,
                "The detached editor renderer is unavailable",
                "The detached editor owner is unavailable",
            ) {
                Ok(target) => target,
                Err(error) => return done(Err(error)),
            };
            let authority = TabActivationAuthority::NativeCommand {
                operation,
                expected,
                owner: target.clone(),
            };
            return self.hooks.reveal_captured_many(
                authority,
                target,
                Vec::new(),
                cancel.clone(),
                cancel,
                Box::new(move |result| {
                    drop(diagram);
                    done(result.map(|()| true));
                }),
            );
        }
        if self.inner.borrow().manager.is_none() {
            return done(Ok(false));
        }
        let Some(kind) = document_kind(&path) else {
            return self.hooks.notify_unsupported_file_native(
                path,
                operation,
                expected,
                Box::new(move |result| done(result.map(|()| false))),
            );
        };
        let existing = {
            let mut state = self.inner.borrow_mut();
            let crate::tabs::state::Inner {
                manager, bridge, ..
            } = &mut *state;
            manager.as_ref().and_then(|manager| {
                if kind == main_core::shell::tab_manager::TabKind::Diagram {
                    manager.find_diagram_tab_by_path(bridge, Some(&path))
                } else {
                    manager.find_tab_of_kind_by_path(kind, Some(&path))
                }
            })
        };
        if let Some(id) = existing {
            let state = self.rc();
            return self.hooks.record_recent_file_native(
                path,
                operation.clone(),
                expected.clone(),
                Box::new(move |result| match result {
                    Ok(()) => {
                        state.activate_native_existing(id, operation, expected, diagram, done)
                    }
                    Err(error) => done(Err(error)),
                }),
            );
        }
        if kind == main_core::shell::tab_manager::TabKind::Diagram && diagram.is_none() {
            let key = jscompat::node_path::host::resolve(&[&path]);
            let key = if cfg!(target_os = "linux") {
                key
            } else {
                key.to_lowercase()
            };
            if !DIAGRAM_CHECKING.with(|checking| checking.borrow_mut().insert(key.clone())) {
                let state = self.this.clone();
                DIAGRAM_WAITERS.with(|waiting| {
                    waiting
                        .borrow_mut()
                        .entry(key)
                        .or_default()
                        .push(Box::new(move || {
                            if let Some(state) = state.upgrade() {
                                state.route_native_selected(path, operation, expected, None, done);
                            } else {
                                done(Err("The tab manager is unavailable".into()));
                            }
                        }))
                });
                return;
            }
            let guard = DiagramCheckGuard::new(key);
            let state = self.this.clone();
            self.hooks.diagram_open_refusal_native(
                path.clone(),
                operation.clone(),
                expected.clone(),
                Box::new(move |result| {
                    let Some(state) = state.upgrade() else {
                        return done(Err("The tab manager is unavailable".into()));
                    };
                    match result {
                        Err(error) => done(Err(error)),
                        Ok(Some(reason)) => {
                            let detail = Some(jscompat::node_path::host::basename(&path, None));
                            state.hooks.show_app_warning_native(
                                reason,
                                detail,
                                operation,
                                expected,
                                Box::new(move |result| {
                                    drop(guard);
                                    done(result.map(|()| false));
                                }),
                            );
                        }
                        Ok(None) => state.route_native_selected(
                            path,
                            operation,
                            expected,
                            Some(guard),
                            done,
                        ),
                    }
                }),
            );
            return;
        }
        let Some(request) = editor_request_for_path(kind, &path) else {
            return done(Ok(false));
        };
        let state = self.rc();
        self.hooks.record_recent_file_native(
            path,
            operation.clone(),
            expected.clone(),
            Box::new(move |result| {
                if let Err(error) = result {
                    return done(Err(error));
                }
                state.open_native_editor(
                    request,
                    operation,
                    expected,
                    Box::new(move |result| {
                        drop(diagram);
                        done(result.map(|_| true));
                    }),
                );
            }),
        );
    }

    pub(super) fn activate_native_existing(
        &self,
        id: String,
        operation: NativeInvocationOperation,
        expected: NativeEditorCommand,
        diagram: Option<DiagramCheckGuard>,
        done: Box<dyn FnOnce(Result<bool, String>)>,
    ) {
        let effects = match self.owned_effects("Native command effects are unavailable") {
            Ok(effects) => effects,
            Err(error) => return done(Err(error)),
        };
        let cancel = operation.cancel().clone();
        let shell_owner = match self
            .shell_window()
            .ok_or("The shell window is unavailable")
            .and_then(|shell| {
                crate::tabs::activation::driver::capture_shell_owner(self, &effects, shell)
                    .map_err(|_| "The shell owner is unavailable")
            }) {
            Ok(owner) => owner,
            Err(error) => return done(Err(error.into())),
        };
        let mut prepared = None;
        let admitted = effects.with_native_command_preparation_effect(
            &operation,
            &expected,
            std::slice::from_ref(&shell_owner),
            &cancel,
            &cancel,
            &mut || {
                let mut inner = self.inner.borrow_mut();
                let manager = inner
                    .manager
                    .as_mut()
                    .ok_or("The shell window is unavailable")?;
                let view = manager.web_contents_for_tab(&id);
                prepared = Some((view, manager.prepare_tab_load(&id)?));
                Ok(())
            },
        );
        if let Err(error) = admitted {
            return done(Err(error));
        }
        let Some((view, plan)) = prepared else {
            return done(Err("The native tab activation was not admitted".into()));
        };
        if let Some(plan) = plan {
            let setup = (|| -> Result<_, String> {
                let operation_id = self.owned_id()?;
                let generation = shell_owner
                    .context
                    .renderer()
                    .cloned()
                    .ok_or("The shell owner has no renderer")?;
                self.begin_creation(operation_id)?;
                Ok((operation_id, generation))
            })();
            let (operation_id, generation) = match setup {
                Ok(v) => v,
                Err(error) => {
                    self.cancel_tab_load(plan);
                    return done(Err(error));
                }
            };
            let opener = *plan.opener();
            let context = plan.context().clone();
            let completed = self.rc();
            let completion: Done = Box::new(move |result| {
                completed.finish_creation(operation_id);
                done(result.map(|_| true));
            });
            self.insert_pending_open(
                operation_id,
                self.manager_epoch.get(),
                cancel.clone(),
                generation,
                Step::NativeHydrate {
                    plan,
                    command: operation.clone(),
                    shell: shell_owner,
                    prepared: None,
                },
                Completion::Plain(completion),
                diagram,
            );
            let state = self.rc();
            self.hooks.open_opener_native_command(
                &opener,
                &context,
                operation,
                cancel.clone(),
                cancel,
                Box::new(move |result| {
                    if state.pending_owned.borrow().contains_key(&operation_id) {
                        state.finish_owned_open(
                            operation_id,
                            result.map(super::NativeOpened::Hydrated),
                        );
                    } else if let Ok(loaded) = result {
                        state.discard_hydration(
                            loaded.attempt,
                            loaded.discard,
                            "The native tab activation was cancelled".into(),
                            Box::new(|r| {
                                if let Err(error) = r {
                                    eprintln!("[recovery] {error}");
                                }
                            }),
                            None,
                        );
                    }
                }),
            );
            return;
        }
        let Some(view) = view else {
            return done(Err("The target tab has no editor view".into()));
        };
        let target = match self.capture_view_owner(
            &effects,
            view,
            "The target editor renderer is unavailable",
            "The target editor owner is unavailable",
        ) {
            Ok(target) => target,
            Err(error) => return done(Err(error)),
        };
        let authority = TabActivationAuthority::NativeCommand {
            operation,
            expected,
            owner: target.clone(),
        };
        self.activate_loaded_authorized(
            &id,
            authority,
            target,
            vec![shell_owner],
            cancel.clone(),
            cancel,
            Box::new(move |result| {
                drop(diagram);
                done(result.map(|()| true));
            }),
            None,
            None,
        );
    }
    fn open_mcp_blank_native(
        &self,
        surface: shell_contract::Surface,
        label: &str,
        request: EditorOpen,
        blank: crate::tabs::state::McpBlank,
        operation: NativeInvocationOperation,
        done: Box<dyn FnOnce(Result<shell_contract::ViewId, String>)>,
    ) {
        let expected = match operation.selection() {
            NativeInvocationSelection::NativeCommand(
                command @ NativeEditorCommand::NewDocument { surface: s, .. },
            ) if *s == surface => command.clone(),
            _ => {
                return done(Err(format!(
                    "The selected native command is not a new {label} document"
                )));
            }
        };
        let state = self.rc();
        self.open_native_editor(
            request,
            operation,
            expected,
            Box::new(move |result| {
                done(result.map(|(_, view, _)| {
                    state.inner.borrow_mut().mcp_blank.insert(view, blank);
                    view
                }))
            }),
        );
    }

    pub fn open_mcp_blank_docs_native(
        &self,
        operation: NativeInvocationOperation,
        done: Box<dyn FnOnce(Result<ViewId, String>)>,
    ) {
        self.open_mcp_blank_native(
            Surface::Docs,
            "Docs",
            blank_docs_open(),
            crate::tabs::state::McpBlank::Docs,
            operation,
            done,
        );
    }

    pub fn open_mcp_blank_slides_native(
        &self,
        operation: NativeInvocationOperation,
        done: Box<dyn FnOnce(Result<ViewId, String>)>,
    ) {
        self.open_mcp_blank_native(
            Surface::Slides,
            "Slides",
            EditorOpen::Slides { path: None },
            crate::tabs::state::McpBlank::Slides,
            operation,
            done,
        );
    }

    pub fn open_mcp_blank_sheets_native(
        &self,
        operation: NativeInvocationOperation,
        done: Box<dyn FnOnce(Result<ViewId, String>)>,
    ) {
        self.open_mcp_blank_native(
            Surface::Sheets,
            "Sheets",
            EditorOpen::Sheets {
                path: None,
                new_blank: true,
            },
            crate::tabs::state::McpBlank::Sheets,
            operation,
            done,
        );
    }

    /// A blank document of `kind` through the native `NewDocument` command: the tab opens
    /// through the owned creation path and the folder the click remembered binds to it. A
    /// failure is shown, as a failed create-tab click must not look like a no-op.
    pub(in crate::tabs) fn open_new_native(&self, kind: crate::tabs::open::NewKind) {
        use crate::tabs::open::NewKind;
        let (surface, request) = match kind {
            NewKind::Doc => (Surface::Docs, blank_docs_open()),
            NewKind::Sheet => (
                Surface::Sheets,
                EditorOpen::Sheets {
                    path: None,
                    new_blank: true,
                },
            ),
            NewKind::Slide => (Surface::Slides, EditorOpen::Slides { path: None }),
            NewKind::Markdown => (Surface::Markdown, EditorOpen::Markdown { path: None }),
            NewKind::Html => (Surface::Html, EditorOpen::Html { path: None }),
            NewKind::Mindmap => (Surface::Mindmap, EditorOpen::Mindmap { path: None }),
            NewKind::Diagram => (Surface::Diagram, EditorOpen::Diagram { path: None }),
            NewKind::Hwp => (
                Surface::Hwp,
                EditorOpen::Hwp {
                    path: None,
                    copy: None,
                },
            ),
            NewKind::Pdf => {
                return self.surface_new_tab_error("A blank PDF is a file, not a native document");
            }
        };
        let state = self.rc();
        self.issue_and_open_native(
            NativeEditorCommand::NewDocument {
                surface,
                directory: None,
            },
            request,
            move |result| match result {
                Ok((id, _, _)) => state.bind_pending_dir(kind.key(), Some(&id)),
                Err(error) => state.surface_new_tab_error(&error),
            },
        );
    }

    /// `splitWith`: a create drop with no other document first opens a second
    /// tab on the same document (or a blank one) through the native command that
    /// opens it, so the pane is an editor tab like any other and can leave the
    /// strip again. The manager places the tab once it is there.
    pub(in crate::tabs) fn split_with_native(
        &self,
        tab_id: String,
        intent: Option<SplitDropIntent>,
    ) {
        let duplicate = self
            .inner
            .borrow()
            .manager
            .as_ref()
            .and_then(|manager| manager.split_duplicate_pane(&tab_id, intent.as_ref()));
        let Some(duplicate) = duplicate else {
            self.inner.borrow_mut().manager_call(|manager, host| {
                let _ = manager.split_with(host, &tab_id, intent);
            });
            return;
        };
        let Some(surface) = surface_for_kind(duplicate.kind) else {
            return;
        };
        let expected = match duplicate.file_path {
            Some(path) => NativeEditorCommand::OpenFile {
                surface,
                path: PathBuf::from(path),
            },
            None => NativeEditorCommand::NewDocument {
                surface,
                directory: None,
            },
        };
        let state = self.rc();
        self.issue_and_open_native(expected, duplicate.request, move |result| match result {
            Ok(_) => {
                state.inner.borrow_mut().manager_call(|manager, host| {
                    let _ = manager.split_with(host, &tab_id, intent);
                });
            }
            Err(error) => state
                .hooks
                .warn("[tabs] a tab could not be duplicated to split:", &error),
        });
    }

    /// The imported-PDF Hangul copy (`NativeEditorCommand::HwpCopy`) opened as a new untitled tab.
    pub fn open_hwp_copy_native(
        &self,
        path: String,
        title: String,
        operation: NativeInvocationOperation,
        done: Box<dyn FnOnce(Result<Option<HwpCopyReady>, String>)>,
    ) {
        let expected = NativeEditorCommand::HwpCopy {
            path: std::path::PathBuf::from(&path),
            title: title.clone(),
        };
        let request = EditorOpen::Hwp {
            path: Some(path),
            copy: Some(main_core::shell::tab_manager::HwpCopy {
                title,
                imported_pdf: true,
            }),
        };
        let state = self.rc();
        self.open_native_editor(
            request,
            operation,
            expected,
            Box::new(move |result| {
                done(result.map(|(_, view, generation)| {
                    // no entry means the view already retired, so its copy has nothing to wait for
                    let (reservation, watch) = state.adopted_editor_closure(view, &generation)?;
                    Some(HwpCopyReady {
                        view: (view, generation),
                        reservation,
                        closure: std::sync::Arc::new(move |callback| {
                            watch(Box::new(move |retirement| {
                                if let shell_contract::ipc::NativeBrowserRetirement::Closed(
                                    receipt,
                                ) = retirement
                                {
                                    callback(receipt);
                                }
                            }))
                        }),
                        cleanup: std::sync::Arc::new(|done| {
                            done(Err("The Hangul copy tab has no pending cleanup".into()))
                        }),
                    })
                }));
            }),
        );
    }

    pub(super) fn open_native_editor(
        &self,
        request: EditorOpen,
        operation: NativeInvocationOperation,
        expected: NativeEditorCommand,
        done: Done,
    ) {
        if !operation.is_root_native_command()
            || operation.selection() != &NativeInvocationSelection::NativeCommand(expected.clone())
        {
            return done(Err(
                "The native editor command does not match its selection".into(),
            ));
        }
        let effects = match self.owned_effects("Native command effects are unavailable") {
            Ok(effects) => effects,
            Err(error) => return done(Err(error)),
        };
        let cancel = operation.cancel().clone();
        let mut request = Some(request);
        let mut plan = None;
        let admitted = effects.with_native_command_preparation_effect(
            &operation,
            &expected,
            &[],
            &cancel,
            &cancel,
            &mut || {
                let mut inner = self.inner.borrow_mut();
                let manager = inner
                    .manager
                    .as_mut()
                    .ok_or("The shell window is unavailable")?;
                plan = Some(
                    manager.prepare_editor_open_pure(
                        request
                            .take()
                            .ok_or("The native request was already consumed")?,
                    ),
                );
                Ok(())
            },
        );
        if let Err(error) = admitted {
            return done(Err(error));
        }
        let Some(mut plan) = plan else {
            return done(Err("The native editor reservation was not admitted".into()));
        };
        let id = match self.owned_id() {
            Ok(id) => id,
            Err(error) => {
                self.cancel_owned_step(Step::New(plan));
                return done(Err(error));
            }
        };
        let epoch = self.manager_epoch.get();
        let new_blank = plan.requires_sheets_new_blank();
        let (seed, docs_path, workbook, _) = plan.initialization_inputs();
        let rollback: EditorSeedRollbackStore = Rc::default();
        if plan.reserved_view().is_some() {
            return self.adopt_reserved_spare_editor(
                id,
                epoch,
                cancel,
                plan,
                seed,
                docs_path,
                workbook,
                new_blank,
                rollback,
                None,
                done,
                move |target| TabActivationAuthority::NativeCommand {
                    operation,
                    expected,
                    owner: target.clone(),
                },
            );
        }
        let Some(spec) = plan.creation_spec() else {
            self.cancel_owned_step(Step::New(plan));
            return done(Err(
                "The native editor creation specification is unavailable".into(),
            ));
        };
        let (hooks, selected, command, receipts, cancellation) = (
            self.hooks.clone(),
            operation.clone(),
            expected.clone(),
            rollback.clone(),
            cancel.clone(),
        );
        let initialize = Box::new(
            move |view,
                  created: &RendererGeneration,
                  reservation: &NativeClosureReservation,
                  browser_owner: &NativeBrowserOwner| {
                hooks.commit_native_editor_seed(
                    &selected,
                    &command,
                    view,
                    seed,
                    docs_path,
                    workbook,
                    None,
                    &receipts,
                    created,
                    reservation,
                    browser_owner,
                    &cancellation,
                    &cancellation,
                )
            },
        );
        let (generation, construct) = match self.hooks.prepare_view_native_command(
            &spec,
            operation.clone(),
            rollback.clone(),
            initialize,
            Vec::new(),
            cancel.clone(),
            cancel.clone(),
        ) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.cancel_owned_step(Step::New(plan));
                return done(Err(error.0));
            }
        };
        if let Err(error) = self.begin_creation(id) {
            self.cancel_owned_step(Step::New(plan));
            return done(Err(error));
        }
        self.insert_pending_open(
            id,
            epoch,
            cancel,
            generation,
            Step::New(plan),
            Completion::Plain(done),
            None,
        );
        let state = self.rc();
        construct(Box::new(move |result| match result {
            Ok(ready) => {
                let target = ready.view.owner().clone();
                let authority = TabActivationAuthority::NativeCommandTarget {
                    document: ready.view,
                    expected,
                    owner: target.clone(),
                };
                let binding = to_closure_binding(
                    &ready.reservation,
                    ready.closure,
                    NativeBrowserRegistration::Registered(target.clone()),
                );
                state.finish_new_editor(
                    id,
                    authority,
                    target,
                    Some(ready.cleanup),
                    binding,
                    rollback,
                    true,
                    None,
                );
            }
            Err(failure) => state.settle_creation_failure(id, failure, rollback),
        }));
    }
}
