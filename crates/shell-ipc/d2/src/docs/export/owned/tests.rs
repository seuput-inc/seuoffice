use crate::docs::{
    editors::DocsEditors,
    hosts::{DocsEngineHost, DocsShellHost, Fake},
};
use crate::{kit::IntoIpc, testing::Rt};
use serde_json::json;
use shell_contract::{IpcValue, Surface};
use std::sync::{Arc, Mutex};

use shell_ipc_common::testkit::DeferredWorkers as Deferred;

fn setup(
    case: serde_json::Value,
    workers: Option<Arc<Deferred>>,
) -> (
    Rt,
    Fake,
    shell_contract::ipc::Sender,
    std::rc::Rc<DocsEditors>,
) {
    let fake = Fake::new(&case);
    let installed = fake.clone();
    let mut rt = Rt::new(move |hosts| {
        hosts.insert::<DocsEngineHost>(Arc::new(installed.clone()));
        hosts.insert::<DocsShellHost>(Arc::new(installed));
        hosts.insert(Arc::new(Mutex::new(
            main_core::packages::electron_utils::recovery_store::SharedRecoveryState::new("test"),
        )));
    });
    if let Some(workers) = workers {
        rt.services.workers = workers;
    }
    fake.bind_query_runtime(&rt.services);
    for directory in ["userData", "documents", "temp", "home"] {
        std::fs::create_dir_all(rt.dir.join(directory)).unwrap();
    }
    rt.register(crate::docs::entries).unwrap();
    let sender = rt.view(1, Surface::Docs);
    let editor = rt.provided().all::<DocsEditors>()[0].clone();
    editor.register_view(sender.view).unwrap();
    (rt, fake, sender, editor)
}

fn reserve_headless(
    rt: &Rt,
    sender: shell_contract::ipc::Sender,
    input: &std::path::Path,
    output: &std::path::Path,
    format: &str,
) -> (
    shell_contract::runtime::RendererGeneration,
    shell_contract::ipc::NativeInvocationTarget,
) {
    use shell_contract::{
        ipc::{NativeInvocationIssuer, NativeInvocationSelection},
        runtime::CancelToken,
    };
    let operation = NativeInvocationIssuer::new(CancelToken::default()).issue(
        NativeInvocationSelection::HeadlessExport {
            surface: Surface::Docs,
            input: input.to_path_buf(),
            output: output.to_path_buf(),
            format: format.into(),
            page: None,
            ops: None,
            batch: None,
        },
        CancelToken::default(),
    );
    let renderer = rt.generation(sender.view);
    let target = operation
        .reserve_target(sender.view, renderer.clone())
        .unwrap();
    (renderer, target)
}

#[test]
fn native_evidence_owned_print_requires_its_pending_token_and_rejects_foreign_tokens_and_surfaces()
{
    let (mut rt, fake, sender, _) = setup(json!({}), None);
    let missing = rt
        .invoke_now(
            "docs:owned-print-pdf-buffer",
            sender,
            vec![11906.0.into_ipc(), 16838.0.into_ipc()],
        )
        .unwrap_err();
    assert!(missing.message.contains("pending save token"));
    let foreign_surface = rt.view(2, Surface::Pdf);
    let dispatcher = rt.core_dispatcher(crate::docs::entries);
    let unauthorized = Rt::dispatch_core_invoke(
        &dispatcher,
        foreign_surface,
        "docs:owned-print-pdf-buffer",
        vec![
            11906.0.into_ipc(),
            16838.0.into_ipc(),
            IpcValue::Undefined,
            "foreign-native-request".into_ipc(),
        ],
    )
    .unwrap_err();
    assert!(unauthorized.message.contains("not open to Pdf"));
    let target = rt
        .dir
        .join("not-written.html")
        .to_string_lossy()
        .into_owned();
    let foreign = || "foreign-native-request".into_ipc();
    let calls = vec![
        (
            "docs:owned-print-pdf-buffer",
            vec![
                11906.0.into_ipc(),
                16838.0.into_ipc(),
                IpcValue::Undefined,
                foreign(),
            ],
        ),
        (
            "docs:export-pdf",
            vec![
                "file.docx".into_ipc(),
                11906.0.into_ipc(),
                16838.0.into_ipc(),
                target.clone().into_ipc(),
                IpcValue::Undefined,
                IpcValue::Undefined,
                foreign(),
            ],
        ),
        (
            "docs:export-html",
            vec![
                "file.docx".into_ipc(),
                "<p>content</p>".into_ipc(),
                target.clone().into_ipc(),
                foreign(),
            ],
        ),
        (
            "docs:export-markdown",
            vec![
                "file.docx".into_ipc(),
                "content".into_ipc(),
                IpcValue::Array(vec![]),
                target.clone().into_ipc(),
                foreign(),
            ],
        ),
        (
            "docs:export-hwp",
            vec![
                "file.docx".into_ipc(),
                IpcValue::Undefined,
                target.clone().into_ipc(),
                false.into_ipc(),
                foreign(),
            ],
        ),
        (
            "docs:save-merged-pdf",
            vec![
                "file.docx".into_ipc(),
                IpcValue::Array(vec![]),
                target.clone().into_ipc(),
                IpcValue::Undefined,
                foreign(),
            ],
        ),
        ("docs:pick-export-images-target", vec![foreign()]),
        (
            "docs:take-export-pdf",
            vec![target.clone().into_ipc(), foreign()],
        ),
        (
            "docs:write-export-image",
            vec![
                target.clone().into_ipc(),
                "page.png".into_ipc(),
                "AA==".into_ipc(),
                foreign(),
            ],
        ),
    ];
    let mut refused = serde_json::Map::new();
    for (channel, arguments) in calls {
        let error = rt.invoke_now(channel, sender, arguments).unwrap_err();
        assert!(
            error.message.contains("no longer pending"),
            "{channel}: {}",
            error.message
        );
        refused.insert(channel.into(), error.message.into());
    }
    assert!(!std::path::Path::new(&target).exists());
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .all(|call| !call.to_string().contains("merge_pdfs")
                && !call.to_string().contains("convert_to_hwp"))
    );
    shell_contract::native_evidence::record(
        "docs:owned-print-pdf-buffer",
        &["missing-token", "foreign-token", "unauthorized-surface"],
        &json!({
            "missing-token": { "error": missing.message },
            "foreign-token": {
                "errors": refused,
                "target-written": false,
                "pdf-merge-or-hwp-effect-called": false,
            },
            "unauthorized-surface": { "error": unauthorized.message },
        })
        .to_string(),
    );
}

#[test]
fn native_headless_export_rejects_wrong_path_and_format_before_any_publication() {
    use shell_contract::runtime::CancelToken;
    let (mut rt, _, sender, editor) = setup(json!({"is_headless": true}), None);
    let input = rt.dir.join("input.docx");
    let output = rt.dir.join("selected.html");
    let wrong = rt.dir.join("other.html");
    std::fs::write(&input, b"document").unwrap();
    let (_, target) = reserve_headless(&rt, sender, &input, &output, "html");
    editor.begin_headless_export_native(
        sender.view,
        input.to_string_lossy().into_owned(),
        output.to_string_lossy().into_owned(),
        "html",
        std::time::Duration::from_secs(10),
        &target,
        Box::new(|_| {}),
    );
    let owner = rt.capture_owner(sender.view);
    let out_s = output.to_string_lossy().into_owned();
    for (channel, args) in [
        (
            "docs:export-html",
            vec![
                "input.docx".into_ipc(),
                "<p>text</p>".into_ipc(),
                wrong.to_string_lossy().into_owned().into_ipc(),
            ],
        ),
        (
            "docs:export-markdown",
            vec![
                "input.docx".into_ipc(),
                "text".into_ipc(),
                IpcValue::Array(vec![]),
                out_s.clone().into_ipc(),
            ],
        ),
        (
            "docs:export-pdf",
            vec![
                "input.docx".into_ipc(),
                11906.0.into_ipc(),
                16838.0.into_ipc(),
                out_s.clone().into_ipc(),
            ],
        ),
        (
            "docs:save-merged-pdf",
            vec![
                "input.docx".into_ipc(),
                IpcValue::Array(vec![]),
                out_s.into_ipc(),
            ],
        ),
    ] {
        let err = rt
            .invoke_native(
                channel,
                sender,
                args,
                owner.context.clone(),
                CancelToken::default(),
            )
            .take()
            .unwrap()
            .unwrap_err();
        assert!(
            err.message.contains("selected output"),
            "{channel}: {}",
            err.message
        );
    }
    assert!(!output.exists());
    assert!(!wrong.exists());
    assert!(rt.script().calls.is_empty());
}

#[test]
fn headless_html_and_markdown_use_real_invocation_and_abort_before_publication() {
    use crate::kit::field;
    use shell_contract::{
        hosts::synthetic::{SyntheticNativeOrigin, register_native_invocation_fixture},
        runtime::CancelToken,
    };
    for (format, abort) in [("html", false), ("md", false), ("md", true)] {
        let workers = Arc::new(Deferred::default());
        let (mut rt, _, sender, editor) =
            setup(json!({"is_headless": true}), Some(workers.clone()));
        let input = rt.dir.join("input.docx");
        let output = rt.dir.join(format!("selected.{format}"));
        let image = rt.dir.join("selected_files/image1.png");
        std::fs::write(&input, b"document").unwrap();
        let (renderer, target) = reserve_headless(&rt, sender, &input, &output, format);
        let effects = rt.synthetic();
        let native = SyntheticNativeOrigin::new();
        let first = effects
            .capture_invocation_root(sender.view, &renderer, &native)
            .unwrap();
        register_native_invocation_fixture(&target, first).unwrap();
        editor.begin_headless_export_native(
            sender.view,
            input.to_string_lossy().into_owned(),
            output.to_string_lossy().into_owned(),
            format,
            std::time::Duration::from_secs(10),
            &target,
            Box::new(|_| {}),
        );
        let candidate = effects
            .capture_invocation_docs(sender.view, &renderer, &native)
            .unwrap();
        let (channel, args) = if format == "html" {
            (
                "docs:export-html",
                vec![
                    "input.docx".into_ipc(),
                    "<p>actual</p>".into_ipc(),
                    output.to_string_lossy().into_owned().into_ipc(),
                ],
            )
        } else {
            (
                "docs:export-markdown",
                vec![
                    "input.docx".into_ipc(),
                    "![x](__seuoffice_media__/image1.png)".into_ipc(),
                    IpcValue::Array(vec![crate::kit::obj([
                        ("name", "image1.png".into_ipc()),
                        ("src", "data:image/png;base64,AQID".into_ipc()),
                    ])]),
                    output.to_string_lossy().into_owned().into_ipc(),
                ],
            )
        };
        let pending = rt.invoke_native(
            channel,
            sender,
            args,
            candidate.context,
            CancelToken::default(),
        );
        if abort {
            assert!(editor.fail_headless_export(sender.view, "aborted".into()));
        }
        let job = workers.0.lock().unwrap().pop_front().unwrap();
        let thread = std::thread::spawn(job);
        let reply = rt.wait_pending(&pending);
        thread.join().unwrap();
        if abort {
            assert!(reply.is_err() || field(&reply.unwrap(), "ok") == &IpcValue::Bool(false));
            assert!(!output.exists());
            assert!(!image.exists());
        } else {
            assert_eq!(field(&reply.unwrap(), "ok"), &IpcValue::Bool(true));
            assert!(output.exists());
            if format == "md" {
                assert_eq!(std::fs::read(image).unwrap(), [1, 2, 3]);
            }
        }
    }
}

#[test]
fn native_evidence_owned_print_consumes_real_save_scope_and_waits_for_exact_ack_or_owner_loss() {
    use crate::{kit::field, testing::HostCall};
    use shell_contract::{
        editors::{DocumentEditors, SaveMode},
        runtime::CancelToken,
    };
    let mut observed = serde_json::Map::new();
    for scenario in ["normal-completion", "owner-loss", "effect-failure"] {
        let workers = Arc::new(Deferred::default());
        let (mut rt, _, sender, editor) = setup(json!({}), Some(workers.clone()));
        let origin = rt.capture_owner(sender.view);
        let (result, done) = crate::testing::catch_value();
        let request_cancel = CancelToken::default();
        editor.request_save_owned(
            sender.view,
            SaveMode::SaveAs,
            origin.clone(),
            request_cancel.clone(),
            done,
        );
        rt.drain();
        assert!(result.borrow().is_none(), "{scenario}");
        let event = rt
            .events()
            .into_iter()
            .find(|event| event.channel == "docs:close-save-request")
            .unwrap();
        let token = field(&event.args[0], "requestId").clone();
        assert!(matches!(&token, IpcValue::String(_)));
        let destination = editor
            .0
            .pending_save_destination(crate::kit::as_str(&token).unwrap())
            .unwrap();
        if scenario != "effect-failure" {
            rt.script().pdf = Some(b"%PDF owned result".to_vec());
        }
        let printing = rt.invoke_native(
            "docs:owned-print-pdf-buffer",
            sender,
            vec![
                11906.0.into_ipc(),
                16838.0.into_ipc(),
                IpcValue::Undefined,
                token.clone(),
            ],
            destination.context.clone(),
            request_cancel.clone(),
        );
        assert!(printing.take().is_none());
        assert!(result.borrow().is_none());
        if scenario == "owner-loss" {
            rt.replace_renderer(sender.view);
        }
        let jobs = std::mem::take(&mut *workers.0.lock().unwrap());
        assert_eq!(jobs.len(), 1);
        for job in jobs {
            job();
        }
        rt.drain();
        let printed = printing.take().unwrap();
        if scenario == "owner-loss" {
            assert!(printed.is_err());
            assert!(result.borrow().as_ref().unwrap().is_err());
            assert!(
                !rt.script()
                    .calls
                    .contains(&HostCall::PrintToPdf(sender.view))
            );
            observed.insert(
                scenario.into(),
                json!({
                    "print-answer": "error",
                    "save-request-settled": "error",
                    "printToPDF-called": false,
                }),
            );
        } else {
            let printed = printed.unwrap();
            assert_eq!(
                field(&printed, "ok"),
                &(scenario == "normal-completion").into_ipc()
            );
            if scenario == "normal-completion" {
                assert_eq!(
                    field(&printed, "base64"),
                    &"JVBERiBvd25lZCByZXN1bHQ=".into_ipc()
                );
            } else {
                assert!(
                    matches!(field(&printed, "error"), IpcValue::String(error) if error.contains("printToPDF failed"))
                );
            }
            assert!(result.borrow().is_none());
            assert_eq!(
                rt.script()
                    .calls
                    .iter()
                    .filter(|call| **call == HostCall::PrintToPdf(sender.view))
                    .count(),
                1
            );
            rt.send_native(
                "docs:close-save-result",
                sender,
                vec![true.into_ipc(), "foreign-token".into_ipc()],
                destination.context.clone(),
                request_cancel.clone(),
            );
            assert!(result.borrow().is_none());
            let saved = scenario == "normal-completion";
            rt.send_native(
                "docs:close-save-result",
                sender,
                vec![saved.into_ipc(), token],
                destination.context.clone(),
                request_cancel.clone(),
            );
            assert_eq!(result.borrow_mut().take().unwrap().unwrap(), saved);
            let answer = if saved {
                json!({ "ok": true, "base64": "JVBERiBvd25lZCByZXN1bHQ=" })
            } else {
                json!({ "ok": false, "error": crate::kit::as_str(field(&printed, "error")).unwrap() })
            };
            observed.insert(
                scenario.into(),
                json!({
                    "print-answer": answer,
                    "foreign-save-result-ignored": true,
                    "exact-save-result-settled-with": saved,
                    "printToPDF-calls": 1,
                }),
            );
        }
        assert!(!request_cancel.is_cancelled());
    }
    shell_contract::native_evidence::record(
        "docs:owned-print-pdf-buffer",
        &["normal-completion", "owner-loss", "effect-failure"],
        &serde_json::Value::Object(observed).to_string(),
    );
}
