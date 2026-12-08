use super::Hooks;
use crate::host::menu::{
    ExistingDocumentSavedMenu, RecoverySavedMenu, SavedDocumentMenu, SavedMenu, doc_links,
};
use main_core::shell::tab_manager::TabKind;
use shell_contract::{
    ViewId,
    hosts::{OwnedEffectsHost, SavedSessionReceipt},
    ipc::{
        NativeExistingDocumentBinding, NativeRequestOwner, NativeSaveDestination,
        NativeSavedDocument, RecoverySeedReceipt,
    },
    runtime::CancelToken,
};
use shell_ipc_w::tabs::{
    SavedPublication, SavedTabAck, TabsState, window_snapshot::WindowReservation,
};
use std::sync::Arc;

fn captured_title_target<T>(
    captured: Option<(WindowReservation, T)>,
    requested: &WindowReservation,
) -> Result<T, String> {
    let (reservation, target) = captured.ok_or("saved detached window is unavailable")?;
    if !reservation.same_reservation(requested) {
        return Err("saved detached window was replaced".into());
    }
    Ok(target)
}

#[derive(Clone)]
enum SavedMenuHandle {
    Owned(Option<SavedMenu>),
    Recovery(Option<RecoverySavedMenu>),
    Existing(Option<ExistingDocumentSavedMenu>),
    Document(Option<SavedDocumentMenu>),
}

impl SavedMenuHandle {
    fn emit(&self, channel: &str, args: Vec<shell_contract::IpcValue>) -> Result<(), String> {
        match self {
            Self::Owned(Some(menu)) => menu.emit(channel, args),
            Self::Recovery(Some(menu)) => menu.emit(channel, args),
            Self::Existing(Some(menu)) => menu.emit(channel, args),
            Self::Document(Some(menu)) => menu.emit(channel, args),
            _ => Ok(()),
        }
    }

    fn refresh(self, done: Box<dyn FnOnce(Result<(), String>)>) {
        match self {
            Self::Owned(menu) => doc_links::refresh_saved_menu(menu, done),
            Self::Recovery(menu) => doc_links::refresh_recovery_saved_menu(menu, done),
            Self::Existing(menu) => doc_links::refresh_existing_document_saved_menu(menu, done),
            Self::Document(menu) => doc_links::refresh_saved_document_menu(menu, done),
        }
    }

    fn accept_completed_snapshot(&self) -> Result<(), String> {
        match self {
            Self::Owned(Some(menu)) => menu.accept_completed_snapshot(),
            _ => Ok(()),
        }
    }
}

#[derive(Clone)]
enum SavedGate {
    Owned {
        origin: NativeRequestOwner,
        destination: NativeRequestOwner,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
    },
    Recovery {
        receipt: RecoverySeedReceipt,
        receiver: NativeRequestOwner,
        cancel: CancelToken,
        pending: CancelToken,
        effects: OwnedEffectsHost,
    },
    Existing {
        destination: NativeSaveDestination,
        binding: NativeExistingDocumentBinding,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
    },
    Document {
        document: NativeSavedDocument,
        participants: Vec<NativeRequestOwner>,
        cancel: CancelToken,
        pending: CancelToken,
        additional: Vec<CancelToken>,
        effects: OwnedEffectsHost,
    },
}

impl SavedGate {
    fn saved_view(&self) -> ViewId {
        match self {
            Self::Owned { destination, .. } => destination.view,
            Self::Recovery { receiver, .. } => receiver.view,
            Self::Existing { binding, .. } => binding.owner().view,
            Self::Document { document, .. } => document.owner().view,
        }
    }

    fn effects(&self) -> &OwnedEffectsHost {
        match self {
            Self::Owned { effects, .. }
            | Self::Recovery { effects, .. }
            | Self::Existing { effects, .. }
            | Self::Document { effects, .. } => effects,
        }
    }

    fn with_effect(
        &self,
        extra_target: Option<&NativeRequestOwner>,
        mut f: impl FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let with_targets = |base: &[NativeRequestOwner]| match extra_target {
            Some(target) => {
                let mut targets = base.to_vec();
                targets.push(target.clone());
                targets
            }
            None => base.to_vec(),
        };
        match self {
            Self::Owned {
                origin,
                participants,
                cancel,
                pending,
                additional,
                effects,
                ..
            } => {
                let targets = with_targets(participants);
                let extra: Vec<_> = additional.iter().collect();
                effects
                    .with_owned_effect_many_extra(origin, &targets, cancel, pending, &extra, &mut f)
            }
            Self::Recovery {
                receipt,
                receiver,
                cancel,
                pending,
                effects,
            } => match extra_target {
                Some(target) => effects.with_recovery_open_effect_many(
                    receipt,
                    receiver,
                    std::slice::from_ref(target),
                    cancel,
                    pending,
                    &mut f,
                ),
                None => effects
                    .with_recovery_open_effect_pending(receipt, receiver, cancel, pending, &mut f),
            },
            Self::Existing {
                destination,
                participants,
                cancel,
                pending,
                additional,
                effects,
                ..
            } => {
                let targets = with_targets(participants);
                let extra: Vec<_> = additional.iter().collect();
                effects.with_existing_document_destination_effect(
                    destination,
                    destination.path(),
                    &targets,
                    cancel,
                    pending,
                    &extra,
                    &mut f,
                )
            }
            Self::Document {
                document,
                participants,
                cancel,
                pending,
                additional,
                effects,
            } => {
                let targets = with_targets(participants);
                let extra: Vec<_> = additional.iter().collect();
                effects.with_native_saved_document_input(
                    document,
                    &targets,
                    cancel,
                    pending,
                    &extra,
                    &mut |_| f(),
                )
            }
        }
    }

    fn capture_menu(&self) -> Result<SavedMenuHandle, String> {
        Ok(match self {
            Self::Owned {
                origin,
                destination,
                participants,
                cancel,
                pending,
                additional,
                effects,
            } => SavedMenuHandle::Owned(SavedMenu::capture_many_extra(
                origin,
                destination,
                participants,
                cancel,
                pending,
                additional,
                effects,
            )?),
            Self::Recovery {
                receipt,
                receiver,
                cancel,
                pending,
                effects,
            } => SavedMenuHandle::Recovery(RecoverySavedMenu::capture(
                receipt, receiver, cancel, pending, effects,
            )?),
            Self::Existing {
                binding,
                participants,
                cancel,
                pending,
                additional,
                effects,
                ..
            } => SavedMenuHandle::Existing(ExistingDocumentSavedMenu::capture(
                binding,
                participants,
                cancel,
                pending,
                additional,
                effects,
            )?),
            Self::Document {
                document,
                participants,
                cancel,
                pending,
                additional,
                effects,
            } => SavedMenuHandle::Document(SavedDocumentMenu::capture(
                document,
                participants,
                cancel,
                pending,
                additional,
                effects,
            )?),
        })
    }

    fn capture_window(
        &self,
        hooks: &Hooks,
        saved_view: ViewId,
    ) -> Option<(WindowReservation, Arc<crate::views::NativeWindowLifecycle>)> {
        match self {
            Self::Document { document, .. } => hooks
                .cx
                .views
                .view_window_captured(saved_view, document.target().created())
                .ok()
                .map(|(window, lifecycle)| {
                    (WindowReservation::new(window, lifecycle.clone()), lifecycle)
                }),
            _ => hooks
                .services
                .views
                .sender_of(saved_view)
                .and_then(|sender| {
                    hooks
                        .cx
                        .views
                        .window_lifecycle(sender.window)
                        .map(|lifecycle| {
                            (
                                WindowReservation::new(sender.window, lifecycle.clone()),
                                lifecycle,
                            )
                        })
                }),
        }
    }

    fn post_title(
        &self,
        ui: &Arc<dyn shell_contract::runtime::Thread>,
        lifecycle: Arc<crate::views::NativeWindowLifecycle>,
        title: String,
        done: Box<dyn FnOnce(Result<(), String>) + Send>,
    ) {
        match self {
            Self::Owned {
                origin,
                participants,
                cancel,
                pending,
                additional,
                effects,
                ..
            } => effects.post_ui_owned_many_extra(
                origin.clone(),
                participants.clone(),
                cancel.clone(),
                pending.clone(),
                additional.clone(),
                Box::new(move || lifecycle.set_title(&title)),
                done,
            ),
            Self::Recovery {
                receipt,
                receiver,
                cancel,
                pending,
                effects,
            } => {
                let (receipt, receiver, cancel, pending, effects) = (
                    receipt.clone(),
                    receiver.clone(),
                    cancel.clone(),
                    pending.clone(),
                    effects.clone(),
                );
                ui.post(Box::new(move || {
                    let mut action = Some(move || lifecycle.set_title(&title));
                    let mut accepted = None;
                    let result = effects
                        .with_recovery_open_effect_pending(
                            &receipt,
                            &receiver,
                            &cancel,
                            &pending,
                            &mut || {
                                accepted = action.take();
                                Ok(())
                            },
                        )
                        .and_then(|()| {
                            accepted.ok_or("the detached title action was not admitted")?()
                        });
                    done(result);
                }));
            }
            Self::Existing {
                binding,
                participants,
                cancel,
                pending,
                additional,
                effects,
                ..
            } => effects.post_ui_existing_document_save_extra(
                binding.clone(),
                participants.clone(),
                cancel.clone(),
                pending.clone(),
                additional.clone(),
                Box::new(move || lifecycle.set_title(&title)),
                done,
            ),
            Self::Document {
                document,
                participants,
                cancel,
                pending,
                additional,
                effects,
            } => effects.post_ui_native_saved_document_input(
                document.clone(),
                participants.clone(),
                cancel.clone(),
                pending.clone(),
                additional.clone(),
                Box::new(move || lifecycle.set_title(&title)),
                done,
            ),
        }
    }

    fn note_session_snapshot(
        self,
        session: crate::host::recovery_launch::SavedSessionSnapshot,
        updates: Vec<shell_ipc_w::tabs::SavedSessionUpdate>,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        match self {
            Self::Owned {
                origin,
                participants,
                cancel,
                pending,
                additional,
                effects,
                ..
            } => crate::host::recovery_launch::note_live_session_snapshot_owned(
                session,
                updates,
                origin,
                participants,
                cancel,
                pending,
                additional,
                effects,
                done,
            ),
            Self::Recovery {
                receipt,
                receiver,
                cancel,
                pending,
                effects,
            } => crate::host::recovery_launch::note_live_session_snapshot_recovery(
                session, updates, receipt, receiver, cancel, pending, effects, done,
            ),
            Self::Existing {
                destination,
                participants,
                cancel,
                pending,
                additional,
                effects,
                ..
            } => crate::host::recovery_launch::note_live_session_snapshot_existing_document(
                session,
                updates,
                destination,
                participants,
                cancel,
                pending,
                additional,
                effects,
                done,
            ),
            Self::Document {
                document,
                participants,
                cancel,
                pending,
                additional,
                effects,
            } => crate::host::recovery_launch::note_live_session_snapshot_saved_document(
                session,
                updates,
                document,
                participants,
                cancel,
                pending,
                additional,
                effects,
                done,
            ),
        }
    }
}

fn prepare_with(hooks: &Hooks, gate: SavedGate) -> Result<SavedPublication, String> {
    gate.with_effect(None, || Ok(()))?;
    let saved_view = gate.saved_view();
    let tabs = hooks
        .provided
        .all::<TabsState>()
        .into_iter()
        .next()
        .ok_or("tab services unavailable")?;
    let (strip, detached) = tabs.session_snapshot()?;
    let mut rows = Vec::new();
    for tab in strip
        .get("tabs")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .chain(detached.iter())
    {
        if let Some(id) = tab.get("id").and_then(serde_json::Value::as_str)
            && let Some(view) = tabs.tab_contents(id)
        {
            rows.push((id.to_owned(), view));
        }
    }
    let is_recovery = matches!(gate, SavedGate::Recovery { .. });
    let present = !is_recovery || rows.iter().any(|(_, view)| *view == saved_view);
    let session = if present {
        crate::host::recovery_launch::capture_saved_session(&strip, &detached, &rows, saved_view)?
    } else {
        crate::host::recovery_launch::capture_activation_session(&strip, &detached, &rows)?
    };
    let menu = gate.capture_menu()?;
    let hwp = hooks
        .provided
        .all::<shell_ipc_d2::hwp::HwpEditors>()
        .into_iter()
        .next();
    let mut hwp_targets = Vec::new();
    for (id, view) in &rows {
        if tabs
            .details_of(*view)
            .is_some_and(|details| details.kind == TabKind::Hwp)
        {
            let target = (|| {
                let generation = hooks
                    .services
                    .views
                    .renderer_generation(*view)
                    .ok_or("HWP renderer unavailable")?;
                let native = gate.effects().capture_owner(*view, &generation)?;
                shell_contract::editors::editor_for(&hooks.provided, *view)
                    .ok_or("HWP editor unavailable")?
                    .capture_document_owner(*view, native)
                    .map_err(|error| error.to_string())
            })();
            hwp_targets.push((id.clone(), *view, target));
        }
    }
    let native_window = gate.capture_window(hooks, saved_view);
    let core = hooks.services.core.clone();
    let ui = hooks.services.ui.clone();
    let session_menu = menu.clone();
    let session_gate = gate.clone();
    let publish = std::rc::Rc::new(
        move |ack: SavedTabAck, done: Box<dyn FnOnce(Result<(), String>)>| {
            if let Err(error) = gate.with_effect(None, || Ok(())) {
                return done(Err(error));
            }
            if let Some(args) = ack.event_args()
                && let Err(error) = menu.emit("tabs:changed", args)
            {
                return done(Err(error));
            }
            if let Some(changed) = &ack.changed {
                if let Some(shell) = ack.shell {
                    let ids: Vec<_> = changed.tabs.iter().map(|tab| tab.id.clone()).collect();
                    if let Err(error) = gate.with_effect(None, || {
                        crate::host::recovery_openers::retain_bound(shell.window, &ids);
                        Ok(())
                    }) {
                        return done(Err(error));
                    }
                }
                for (id, view, target) in &hwp_targets {
                    let Some(tab) = changed.tabs.iter().find(|tab| &tab.id == id) else {
                        continue;
                    };
                    let target = match target {
                        Ok(target) => target,
                        Err(error) => return done(Err(error.clone())),
                    };
                    let Some(hwp) = &hwp else {
                        return done(Err("HWP recovery service unavailable".into()));
                    };
                    if let Err(error) = gate.with_effect(Some(target), || {
                        hwp.set_recovery_title(*view, &tab.title);
                        Ok(())
                    }) {
                        return done(Err(error));
                    }
                }
            }
            let menu = menu.clone();
            let refresh = move |result: Result<(), String>| match result {
                Err(error) => done(Err(error)),
                Ok(()) => menu.refresh(done),
            };
            match ack.detached_title {
                Some((reservation, title)) => {
                    let lifecycle = match captured_title_target(native_window.clone(), &reservation)
                    {
                        Ok(lifecycle) => lifecycle,
                        Err(error) => return refresh(Err(error)),
                    };
                    let reply = shell_ipc_w::home_files::back_to_core(core.clone(), refresh);
                    gate.post_title(&ui, lifecycle, title, reply);
                }
                None => refresh(Ok(())),
            }
        },
    );
    let session = Box::new(move |ack: SavedTabAck| {
        if present {
            let Some(id) = ack
                .session_views
                .iter()
                .find(|(_, view)| *view == saved_view)
                .map(|(id, _)| id)
            else {
                return Err("saved session lost its captured document".into());
            };
            if !rows.iter().any(|(captured, _)| captured == id) {
                return Err("saved session tab identity changed".into());
            }
            if let Some(path) = &ack.saved_path {
                if let SavedGate::Document { document, .. } = &session_gate
                    && std::path::Path::new(path) != document.target().path().path()
                {
                    return Err("saved session path does not match its retained input".into());
                }
                let row = ack
                    .session_strip
                    .get("tabs")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .chain(ack.session_detached.iter())
                    .find(|row| {
                        row.get("id").and_then(serde_json::Value::as_str) == Some(id.as_str())
                    });
                if row
                    .and_then(|row| row.get("filePath"))
                    .and_then(serde_json::Value::as_str)
                    != Some(path.as_str())
                {
                    return Err("saved session final path does not match its committed tab".into());
                }
            }
        } else if ack
            .session_views
            .iter()
            .any(|(_, view)| *view == saved_view)
        {
            return Err("saved session unexpectedly acquired the recovery document".into());
        }
        Ok(SavedSessionReceipt::Pending(Box::new(move |done| {
            if let Err(error) = session_menu.accept_completed_snapshot() {
                return done(Err(error));
            }
            session_gate.note_session_snapshot(session, ack.session_updates, done);
        })))
    });
    Ok(SavedPublication { publish, session })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    hooks: &Hooks,
    origin: NativeRequestOwner,
    destination: NativeRequestOwner,
    mut participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    effects: OwnedEffectsHost,
) -> Result<SavedPublication, String> {
    participants.push(destination.clone());
    prepare_with(
        hooks,
        SavedGate::Owned {
            origin,
            destination,
            participants,
            cancel,
            pending,
            additional,
            effects,
        },
    )
}

pub(super) fn prepare_recovery(
    hooks: &Hooks,
    receipt: RecoverySeedReceipt,
    receiver: NativeRequestOwner,
    cancel: CancelToken,
    pending: CancelToken,
    effects: OwnedEffectsHost,
) -> Result<SavedPublication, String> {
    prepare_with(
        hooks,
        SavedGate::Recovery {
            receipt,
            receiver,
            cancel,
            pending,
            effects,
        },
    )
}

pub(super) fn prepare_existing_document(
    hooks: &Hooks,
    destination: NativeSaveDestination,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    effects: OwnedEffectsHost,
) -> Result<SavedPublication, String> {
    let binding = destination.binding().clone();
    prepare_with(
        hooks,
        SavedGate::Existing {
            destination,
            binding,
            participants,
            cancel,
            pending,
            additional,
            effects,
        },
    )
}

pub(super) fn prepare_saved_document(
    hooks: &Hooks,
    document: NativeSavedDocument,
    participants: Vec<NativeRequestOwner>,
    cancel: CancelToken,
    pending: CancelToken,
    additional: Vec<CancelToken>,
    effects: OwnedEffectsHost,
) -> Result<SavedPublication, String> {
    prepare_with(
        hooks,
        SavedGate::Document {
            document,
            participants,
            cancel,
            pending,
            additional,
            effects,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use shell_ipc_w::tabs::window_snapshot::{
        NativeWindowGuard, NativeWindowProof, WindowObservation, WindowReservation,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct Guard;
    impl NativeWindowGuard for Guard {
        fn revision(&self) -> u64 {
            0
        }
        fn stable(&self) -> bool {
            true
        }
        fn destroyed(&self) -> bool {
            false
        }
    }
    struct Proof(Arc<AtomicUsize>);
    impl NativeWindowProof for Proof {
        fn lock(&self) -> Box<dyn NativeWindowGuard + '_> {
            Box::new(Guard)
        }
        fn observe(
            self: Arc<Self>,
            done: Box<dyn FnOnce(Result<WindowObservation, String>) + Send>,
        ) {
            done(Err("No native window exists in this fixture".into()));
        }
        fn set_title(&self, _: &str) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn detached_saved_title_never_targets_replacement_window() {
        let writes = Arc::new(AtomicUsize::new(0));
        let original =
            WindowReservation::new(shell_contract::WindowId(4), Arc::new(Proof(writes.clone())));
        let replacement = WindowReservation::new(
            shell_contract::WindowId(4),
            Arc::new(Proof(Arc::new(AtomicUsize::new(0)))),
        );
        let captured = Some((original.clone(), original.clone()));
        assert!(captured_title_target(captured.clone(), &replacement).is_err());
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        captured_title_target(captured, &original)
            .unwrap()
            .set_title("saved.docx")
            .unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }
}
