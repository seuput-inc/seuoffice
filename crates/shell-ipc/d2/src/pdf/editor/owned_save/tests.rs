use super::super::{
    PdfEditors, fakes,
    hosts::{PdfEngineHost, PdfShellHost},
};
use crate::{
    kit::{IntoIpc, field, obj},
    testing::Rt,
};
use main_core::packages::electron_utils::recovery_store::SharedRecoveryState;
use shell_contract::{
    IpcValue, Surface,
    editors::DocumentEditors,
    hosts::{
        OwnedEffects, OwnedEffectsHost,
        synthetic::{RecordedEvents, SyntheticOwnedEffects},
    },
    ipc::NativeRequestOwner,
    runtime::{CancelToken, RendererGeneration},
};
use shell_ipc_common::testkit::DeferredWorkers;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};

fn pdf_rt_with_standalone() -> (
    Rt,
    Arc<SyntheticOwnedEffects>,
    RecordedEvents,
    Arc<DeferredWorkers>,
) {
    let (effects, events) = SyntheticOwnedEffects::standalone();
    let installed = effects.clone();
    let mut rt = Rt::new(move |hosts| {
        hosts.insert::<PdfEngineHost>(fakes::engine(&serde_json::Value::Null));
        hosts.insert::<PdfShellHost>(fakes::shell(&serde_json::Value::Null));
        hosts.insert::<OwnedEffectsHost>(installed);
        hosts.insert(Arc::new(Mutex::new(SharedRecoveryState::new("test"))));
        crate::pdf::tools::fakes(hosts, &serde_json::Value::Null);
    });
    let workers = Arc::new(DeferredWorkers::default());
    rt.services.workers = workers.clone();
    rt.register(crate::pdf::entries).unwrap();
    (rt, effects, events, workers)
}

fn drain_deferred(rt: &mut Rt, workers: &DeferredWorkers) {
    while workers.run_next() {
        rt.drain();
    }
}

#[test]
fn owned_pdf_save_requires_exact_reply_and_native_write_and_rejects_cancelled_publish() {
    for cancel_before_write in [false, true] {
        let (mut rt, effects, events, workers) = pdf_rt_with_standalone();
        let sender = rt.view(1, Surface::Pdf);
        let source = rt.dir.join("source.pdf");
        let target = rt.dir.join("target.pdf");
        std::fs::write(&source, b"%PDF original").unwrap();
        let editor = rt.provided().all::<PdfEditors>().pop().unwrap();
        editor.open_view(sender.view, source.to_str());
        let renderer = rt.services.views.renderer_generation(sender.view).unwrap();
        let origin = effects.capture_owner(sender.view, &renderer).unwrap();
        let cancel = CancelToken::default();
        let completed = Rc::new(RefCell::new(None));
        let result = completed.clone();
        editor.save_to_path_owned(
            sender.view,
            target.clone(),
            origin.clone(),
            cancel.clone(),
            Box::new(move |answer| *result.borrow_mut() = Some(answer)),
        );
        let callback_context = editor
            .0
            .st
            .borrow()
            .views
            .get(&sender.view)
            .unwrap()
            .owned_save
            .as_ref()
            .unwrap()
            .destination
            .context
            .clone();
        let (_, event) = events.lock().unwrap().pop().unwrap();
        let id = event[1].clone();
        rt.send(
            "pdf:save-as-result",
            sender,
            vec![true.into_ipc(), id.clone()],
        );
        assert!(completed.borrow().is_none());
        let request = |id: IpcValue| {
            obj([
                ("path", source.to_string_lossy().into_owned().into_ipc()),
                (
                    "targetPath",
                    target.to_string_lossy().into_owned().into_ipc(),
                ),
                ("ownedSaveId", id),
            ])
        };
        let wrong = rt
            .invoke_now("pdf:save", sender, vec![request("wrong".into_ipc())])
            .unwrap();
        assert_eq!(field(&wrong, "ok"), &false.into_ipc());
        assert!(!target.exists());
        let pending = rt.invoke_native(
            "pdf:save",
            sender,
            vec![request(id.clone())],
            callback_context,
            CancelToken::default(),
        );
        if cancel_before_write {
            cancel.cancel();
        }
        drain_deferred(&mut rt, &workers);
        if cancel_before_write {
            assert!(!target.exists());
            assert!(completed.borrow().as_ref().unwrap().is_err());
            assert_eq!(
                field(&pending.take().unwrap().unwrap(), "ok"),
                &false.into_ipc()
            );
        } else {
            assert_eq!(std::fs::read(&target).unwrap(), b"%PDF original");
            assert_eq!(
                field(&pending.take().unwrap().unwrap(), "ok"),
                &true.into_ipc()
            );
            rt.send("pdf:save-as-result", sender, vec![true.into_ipc(), id]);
            assert!(completed.borrow().as_ref().unwrap().is_ok());
        }
    }
}

#[test]
fn native_pdf_save_binds_exact_path_and_respects_callback_cancellation() {
    for cancel_callback in [false, true] {
        let (mut rt, effects, events, workers) = pdf_rt_with_standalone();
        let sender = rt.view(1, Surface::Pdf);
        let source = rt.dir.join("native-source.pdf");
        let target = rt.dir.join("native-target.pdf");
        let foreign = rt.dir.join("foreign.pdf");
        std::fs::write(&source, b"%PDF original").unwrap();
        let editor = rt.provided().all::<PdfEditors>().pop().unwrap();
        editor.open_view(sender.view, source.to_str());
        let renderer = rt.services.views.renderer_generation(sender.view).unwrap();
        let mut owner = effects.capture_owner(sender.view, &renderer).unwrap();
        owner.context = owner.context.with_document_lease(RendererGeneration::new());
        let owner = editor.capture_document_owner(sender.view, owner).unwrap();
        let issuer = shell_contract::ipc::NativeInvocationIssuer::new(CancelToken::default());
        let binding = issuer
            .issue_existing_document_save(
                Surface::Pdf,
                sender.view,
                shell_contract::ipc::NativeSaveSelection::ExactPath(target.clone()),
                owner.clone(),
                CancelToken::default(),
            )
            .unwrap();
        let rejected = Rc::new(RefCell::new(None));
        let out = rejected.clone();
        editor.save_to_path_native(
            sender.view,
            foreign.clone(),
            binding.clone(),
            CancelToken::default(),
            CancelToken::default(),
            Box::new(move |result| *out.borrow_mut() = Some(result)),
        );
        assert!(rejected.borrow().as_ref().unwrap().is_err());
        assert!(!foreign.exists());
        let completed = Rc::new(RefCell::new(None));
        let out = completed.clone();
        editor.save_to_path_native(
            sender.view,
            target.clone(),
            binding,
            CancelToken::default(),
            CancelToken::default(),
            Box::new(move |result| *out.borrow_mut() = Some(result)),
        );
        let (_, event) = events.lock().unwrap().pop().unwrap();
        let id = event[1].clone();
        let callback_cancel = CancelToken::default();
        let request = obj([
            ("path", source.to_string_lossy().into_owned().into_ipc()),
            (
                "targetPath",
                target.to_string_lossy().into_owned().into_ipc(),
            ),
            ("ownedSaveId", id.clone()),
        ]);
        let foreign_owner = effects.capture_owner(sender.view, &renderer).unwrap();
        let denied = rt.invoke_native(
            "pdf:save",
            sender,
            vec![request.clone()],
            foreign_owner.context,
            CancelToken::default(),
        );
        assert_eq!(
            field(&denied.take().unwrap().unwrap(), "ok"),
            &false.into_ipc()
        );
        assert!(!target.exists());
        let pending = rt.invoke_native(
            "pdf:save",
            sender,
            vec![request],
            owner.context.clone(),
            callback_cancel.clone(),
        );
        if cancel_callback {
            callback_cancel.cancel();
        }
        drain_deferred(&mut rt, &workers);
        if cancel_callback {
            assert!(!target.exists());
            assert_eq!(
                field(&pending.take().unwrap().unwrap(), "ok"),
                &false.into_ipc()
            );
        } else {
            assert_eq!(std::fs::read(&target).unwrap(), b"%PDF original");
            assert_eq!(
                field(&pending.take().unwrap().unwrap(), "ok"),
                &true.into_ipc()
            );
            rt.send("pdf:save-as-result", sender, vec![true.into_ipc(), id]);
            assert!(completed.borrow().as_ref().unwrap().is_ok());
        }
    }
}

#[test]
fn missing_context_or_owned_host_never_enables_native_admission_legacy_save() {
    for (with_effects, with_context) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let (effects, _) = SyntheticOwnedEffects::standalone();
        let installed = effects.clone();
        let mut rt = Rt::without_synthetic_effects(move |hosts| {
            let engine = fakes::engine_requiring_native_authority(&serde_json::Value::Null);
            assert!(!super::super::hosts::PdfEngine::synthetic_save_capability(
                engine.as_ref()
            ));
            hosts.insert::<PdfEngineHost>(engine);
            hosts.insert::<PdfShellHost>(fakes::shell(&serde_json::Value::Null));
            if with_effects {
                hosts.insert::<OwnedEffectsHost>(installed);
            }
            hosts.insert(Arc::new(Mutex::new(SharedRecoveryState::new("test"))));
            crate::pdf::tools::fakes(hosts, &serde_json::Value::Null);
        });
        rt.register(crate::pdf::entries).unwrap();
        let sender = rt.view(1, Surface::Pdf);
        let editor = rt.provided().all::<PdfEditors>().pop().unwrap();
        editor.open_view(sender.view, None);
        let renderer = rt.services.views.renderer_generation(sender.view).unwrap();
        let context = with_context.then(|| {
            effects
                .capture_owner(sender.view, &renderer)
                .unwrap()
                .context
        });
        let result = editor
            .0
            .direct_save_authority(sender.view, context, CancelToken::default());
        if with_effects && with_context {
            assert!(matches!(result, Ok(Some(_))));
        } else {
            assert!(result.is_err());
        }
    }
    // The legacy oracle is an explicit synthetic host capability, not a missing-owner fallback.
    let (rt, _) = super::super::tests::rt_with(serde_json::Value::Null);
    let sender = rt.view(1, Surface::Pdf);
    let editor = rt.provided().all::<PdfEditors>().pop().unwrap();
    editor.open_view(sender.view, None);
    assert!(
        editor
            .0
            .direct_save_authority(sender.view, None, CancelToken::default())
            .is_err()
    );
    let renderer = rt.services.views.renderer_generation(sender.view).unwrap();
    let effects = rt.services.hosts.get::<OwnedEffectsHost>().unwrap();
    let native = effects.capture_owner(sender.view, &renderer).unwrap();
    assert!(matches!(
        editor
            .0
            .direct_save_authority(sender.view, Some(native.context), CancelToken::default()),
        Ok(Some(_))
    ));
}

#[test]
fn owned_close_waits_for_its_renderer_and_does_not_cancel_parent_request() {
    let (mut rt, effects, events, _) = pdf_rt_with_standalone();
    let sender = rt.view(1, Surface::Pdf);
    let editor = rt.provided().all::<PdfEditors>().pop().unwrap();
    editor.open_view(sender.view, None);
    rt.send("pdf:dirty-changed", sender, vec![true.into_ipc()]);
    rt.script().message.push_back(0);
    let renderer = rt.services.views.renderer_generation(sender.view).unwrap();
    let origin = effects.capture_owner(sender.view, &renderer).unwrap();
    let cancel = CancelToken::default();
    let completed = Rc::new(RefCell::new(None));
    let output = completed.clone();
    editor.request_close_owned(
        sender.view,
        None,
        origin,
        cancel.clone(),
        Box::new(move |result| *output.borrow_mut() = Some(result)),
    );
    rt.drain();
    assert!(completed.borrow().is_none());
    let (_, event) = events.lock().unwrap().pop().unwrap();
    let id = field(&event[0], "ownedSaveId").clone();
    assert_eq!(field(&event[0], "flushAll"), &true.into_ipc());
    rt.send("pdf:close-save-result", sender, vec![false.into_ipc(), id]);
    assert!(matches!(completed.borrow().as_ref(), Some(Ok(false))));
    assert!(!cancel.is_cancelled());
}

#[test]
fn native_revision_stage_rejects_changed_participants_before_retiring() {
    let (rt, _) = super::super::tests::rt_with(serde_json::Value::Null);
    let first = rt.view(1, Surface::Pdf);
    let second = rt.view(2, Surface::Pdf);
    let path = rt.dir.join("shared.pdf");
    std::fs::write(&path, b"%PDF shared").unwrap();
    let editor = rt.provided().all::<PdfEditors>().pop().unwrap();
    editor.open_view(first.view, path.to_str());
    editor.open_view(second.view, path.to_str());
    let effects = rt.services.hosts.get::<OwnedEffectsHost>().unwrap();
    let renderer = rt.services.views.renderer_generation(first.view).unwrap();
    let owner = editor
        .capture_document_owner(
            first.view,
            effects.capture_owner(first.view, &renderer).unwrap(),
        )
        .unwrap();
    let stage = super::NativeSaveRevisionStage::prepare(
        &editor.0,
        first.view,
        path.to_str().unwrap(),
        &owner,
    )
    .unwrap();
    assert_eq!(stage.entries().len(), 2);
    let old = owner.pdf_revision().unwrap().clone();
    let rejected: Result<(), String> =
        stage.commit_admitted(&editor.0, || Err("retirement refused".into()));
    assert!(rejected.is_err());
    assert!(old.is_live());
    editor.0.advance_document_revision(second.view);
    let called = std::cell::Cell::new(false);
    let result = stage.commit_admitted(&editor.0, || {
        called.set(true);
        Ok(())
    });
    assert!(result.is_err());
    assert!(!called.get());
    assert!(old.is_live());
}

#[test]
fn native_in_place_save_renews_binding_and_keeps_callback_live() {
    let mut rt = Rt::new(|hosts| {
        hosts.insert::<PdfEngineHost>(fakes::engine(&serde_json::Value::Null));
        hosts.insert::<PdfShellHost>(fakes::shell(&serde_json::Value::Null));
        hosts.insert(Arc::new(Mutex::new(SharedRecoveryState::new("test"))));
        crate::pdf::tools::fakes(hosts, &serde_json::Value::Null);
    });
    let workers = Arc::new(DeferredWorkers::default());
    rt.services.workers = workers.clone();
    rt.register(crate::pdf::entries).unwrap();
    let sender = rt.view(1, Surface::Pdf);
    let path = rt.dir.join("native-in-place.pdf");
    std::fs::write(&path, b"%PDF original").unwrap();
    let editor = rt.provided().all::<PdfEditors>().pop().unwrap();
    editor.open_view(sender.view, path.to_str());
    rt.send("pdf:dirty-changed", sender, vec![true.into_ipc()]);
    let generation = rt.services.views.renderer_generation(sender.view).unwrap();
    let native = rt
        .services
        .hosts
        .get::<OwnedEffectsHost>()
        .unwrap()
        .capture_owner(sender.view, &generation)
        .unwrap();
    let context = native
        .context
        .clone()
        .with_document_lease(RendererGeneration::new());
    let owner = editor
        .capture_document_owner(
            sender.view,
            NativeRequestOwner {
                view: sender.view,
                context,
            },
        )
        .unwrap();
    let old_revision = owner.pdf_revision().unwrap().clone();
    let issuer = shell_contract::ipc::NativeInvocationIssuer::new(CancelToken::default());
    let binding = issuer
        .issue_existing_document_save(
            Surface::Pdf,
            sender.view,
            shell_contract::ipc::NativeSaveSelection::Mode(shell_contract::editors::SaveMode::Save),
            owner.clone(),
            CancelToken::default(),
        )
        .unwrap();
    let completed = Rc::new(RefCell::new(None));
    let output = completed.clone();
    editor.request_save_native(
        sender.view,
        shell_contract::editors::SaveMode::Save,
        binding,
        CancelToken::default(),
        CancelToken::default(),
        Box::new(move |result| *output.borrow_mut() = Some(result)),
    );
    let event = rt
        .events()
        .into_iter()
        .find(|event| event.channel == "pdf:close-save-request")
        .unwrap();
    let id = field(&event.args[0], "ownedSaveId").clone();
    let callback_cancel = CancelToken::default();
    let request = obj([
        ("path", path.to_string_lossy().into_owned().into_ipc()),
        ("ownedSaveId", id.clone()),
    ]);
    let pending = rt.invoke_native(
        "pdf:save",
        sender,
        vec![request],
        owner.context.clone(),
        callback_cancel.clone(),
    );
    assert!(!old_revision.is_live());
    drain_deferred(&mut rt, &workers);
    assert_eq!(
        field(&pending.take().unwrap().unwrap(), "ok"),
        &true.into_ipc()
    );
    assert!(!callback_cancel.is_cancelled());
    rt.send("pdf:close-save-result", sender, vec![true.into_ipc(), id]);
    assert!(matches!(completed.borrow().as_ref(), Some(Ok(true))));
}
