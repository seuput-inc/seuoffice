use pptx_engine::types::SlideElement;
use shell_contract::IpcValue as V;

use super::super::registry::test_util::{fixture, run, target};
use super::super::registry::{ipc_obj, num_v, text};

fn paragraph(runs: Vec<V>) -> V {
    ipc_obj! { "runs" => V::Array(runs) }
}
fn request(name: &str, id: &str, key: &str, value: V) -> V {
    ipc_obj! { "op" => text(name), "target" => target(id), key => value }
}

#[test]
fn text_and_format_transactions_update_model_and_records() {
    let (mut opened, id) = fixture("Hello 😀");
    let font = request(
        "setFont",
        &id,
        "font",
        ipc_obj! { "fontSizePt" => num_v(24.0), "bold" => V::Bool(true) },
    );
    let edited = paragraph(vec![
        ipc_obj! { "text" => text("안녕 😀"), "srcRun" => num_v(0.0), "fontSize" => num_v(18.0) },
    ]);
    let edit = request("setText", &id, "paragraphs", V::Array(vec![edited]));
    let format = request(
        "setParagraphFormat",
        &id,
        "format",
        ipc_obj! { "lineSpacingPct" => num_v(120.0), "rtl" => V::Bool(false) },
    );
    let result = run(&mut opened, vec![font, edit, format]);
    assert!(result.applied, "{:?}", result.failures);
    let records = result.records.unwrap();
    assert_eq!(records.len(), 3);
    assert_eq!(records[1].before, text("Hello 😀"));
    let V::Object(after) = &records[1].after else {
        panic!("missing text result")
    };
    assert!(
        after
            .iter()
            .any(|(k, v)| k == "note" && matches!(v, V::String(s) if s.contains("24pt → 18pt")))
    );
    let element = opened.deck.slides[0]
        .elements
        .as_ref()
        .unwrap()
        .iter()
        .find(|e| e.id() == id)
        .unwrap();
    let SlideElement::Text(element) = element else {
        panic!("not text")
    };
    let run = &element.text.as_ref().unwrap().paragraphs.as_ref().unwrap()[0]
        .runs
        .as_ref()
        .unwrap()[0];
    assert_eq!(run.text.as_deref(), Some("안녕 😀"));
    assert_eq!(*run.bold, Some(true));
    assert_eq!(run.font_size.as_ref().unwrap().0, 18.0);
}

#[test]
fn invalid_range_and_invalid_links_are_rejected_before_apply() {
    let (mut opened, id) = fixture("Hello 😀");
    let bad_size = request(
        "setFont",
        &id,
        "font",
        ipc_obj! { "fontSizePt" => num_v(4001.0) },
    );
    let bad_link = request(
        "setText",
        &id,
        "paragraphs",
        V::Array(vec![paragraph(vec![ipc_obj! {
            "text" => text("x"),
            "link" => ipc_obj! { "kind" => text("slide"), "slideIndex" => num_v(-1.0) },
        }])]),
    );
    let result = run(&mut opened, vec![bad_size, bad_link]);
    assert!(!result.applied);
    let failures = result.failures.unwrap();
    assert_eq!(failures.len(), 2);
    assert!(failures[0].error.contains("font.fontSizePt"));
    assert!(failures[1].error.contains("runs[].link"));
}
