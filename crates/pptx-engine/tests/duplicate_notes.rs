//! A duplicated slide keeps its speaker notes: the copy gets a notes slide part of its own, so
//! both slides read their notes after a save and a reopen, and editing one leaves the other's.

use pptx_engine::blank::create_blank_pptx;
use pptx_engine::deck::slides::{DuplicateSlideOptions, duplicate_slide};
use pptx_engine::deck::{OpenedPptx, open_pptx, save_pptx};
use pptx_engine::notes::{get_slide_notes, notes_path_for_slide, set_slide_notes};

fn slide_path(opened: &OpenedPptx, index: usize) -> String {
    opened.deck.slides[index]
        .path
        .as_ref()
        .cloned()
        .expect("a slide part path")
}

fn notes_of(opened: &OpenedPptx, index: usize) -> String {
    get_slide_notes(&opened.archive, &slide_path(opened, index)).expect("readable notes")
}

fn reopened(opened: &mut OpenedPptx) -> OpenedPptx {
    open_pptx(&save_pptx(opened).expect("saved")).expect("reopened")
}

fn deck_with_notes() -> OpenedPptx {
    let mut opened = open_pptx(&create_blank_pptx(0.0).expect("blank deck")).expect("opened");
    assert!(set_slide_notes(&mut opened, 0, "opening notes").expect("notes written"));
    reopened(&mut opened)
}

#[test]
fn the_copy_keeps_the_notes_through_a_save_and_a_reopen() {
    let mut opened = deck_with_notes();
    assert_eq!(
        duplicate_slide(&mut opened, 0.0, None).expect("duplicated"),
        Some(1)
    );
    assert_eq!(notes_of(&opened, 1), "opening notes");

    let saved = reopened(&mut opened);
    assert_eq!(saved.deck.slides.len(), 2);
    assert_eq!(notes_of(&saved, 0), "opening notes");
    assert_eq!(notes_of(&saved, 1), "opening notes");

    // a part of its own, registered with the package and pointing back at its slide
    let source = notes_path_for_slide(&saved.archive, &slide_path(&saved, 0))
        .unwrap()
        .unwrap();
    let copy = notes_path_for_slide(&saved.archive, &slide_path(&saved, 1))
        .unwrap()
        .unwrap();
    assert_ne!(source, copy);
    let types = saved.archive.read_text("[Content_Types].xml").unwrap();
    assert!(types.contains(&format!("PartName=\"/{copy}\"")), "{types}");
    let rels = saved.archive.read_rels(&copy).unwrap();
    let owners: Vec<_> = rels
        .values()
        .filter(|rel| rel.r#type.ends_with("/relationships/slide"))
        .map(|rel| rel.target.clone())
        .collect();
    let copy_slide = slide_path(&saved, 1);
    assert_eq!(owners, vec![format!("../{}", &copy_slide["ppt/".len()..])]);
    assert!(
        rels.values()
            .any(|rel| rel.r#type.ends_with("/relationships/notesMaster")),
        "the copy's notes keep their notes master"
    );
}

#[test]
fn editing_one_slides_notes_leaves_the_others() {
    let mut opened = deck_with_notes();
    duplicate_slide(&mut opened, 0.0, None).expect("duplicated");
    assert!(set_slide_notes(&mut opened, 1, "copy notes").unwrap());
    assert!(set_slide_notes(&mut opened, 0, "source notes").unwrap());

    let saved = reopened(&mut opened);
    assert_eq!(notes_of(&saved, 0), "source notes");
    assert_eq!(notes_of(&saved, 1), "copy notes");
}

#[test]
fn two_copies_get_distinct_notes_parts() {
    let mut opened = deck_with_notes();
    duplicate_slide(&mut opened, 0.0, None).expect("duplicated");
    duplicate_slide(&mut opened, 0.0, None).expect("duplicated again");
    let saved = reopened(&mut opened);
    let parts: std::collections::HashSet<_> = (0..3)
        .map(|i| {
            notes_path_for_slide(&saved.archive, &slide_path(&saved, i))
                .unwrap()
                .unwrap()
        })
        .collect();
    assert_eq!(parts.len(), 3);
    assert!((0..3).all(|i| notes_of(&saved, i) == "opening notes"));
}

#[test]
fn a_cleared_copy_and_a_copy_of_a_slide_without_notes_have_none() {
    let mut opened = deck_with_notes();
    let cleared = DuplicateSlideOptions {
        clear_text: Some(true),
    };
    duplicate_slide(&mut opened, 0.0, Some(&cleared)).expect("duplicated");
    let saved = reopened(&mut opened);
    assert_eq!(notes_of(&saved, 1), "");
    assert_eq!(
        notes_path_for_slide(&saved.archive, &slide_path(&saved, 1)).unwrap(),
        None
    );

    let mut plain = open_pptx(&create_blank_pptx(0.0).unwrap()).unwrap();
    duplicate_slide(&mut plain, 0.0, None).expect("duplicated");
    let saved = reopened(&mut plain);
    assert_eq!(
        notes_path_for_slide(&saved.archive, &slide_path(&saved, 1)).unwrap(),
        None
    );
}
