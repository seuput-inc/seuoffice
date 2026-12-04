//! A duplicated slide keeps its speaker notes: the copy gets a notes slide part of its own, so
//! both slides read their notes after a save and a reopen, and editing one leaves the other's.

use pptx_engine::blank::create_blank_pptx;
use pptx_engine::deck::slides::{DuplicateSlideOptions, duplicate_slide};
use pptx_engine::deck::{OpenedPptx, open_pptx, save_pptx};
use pptx_engine::notes::{get_slide_notes, notes_path_for_slide, set_slide_notes};
use pptx_engine::zip::resolve_target;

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

const NOTES_SLIDE_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide";
const SLIDE_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";

fn text_of(opened: &OpenedPptx, path: &str) -> String {
    opened.archive.read_text(path).expect(path).into_owned()
}

fn write(opened: &mut OpenedPptx, path: &str, text: &str) {
    opened
        .archive
        .entries_mut()
        .set(path, text.as_bytes().to_vec());
}

fn rels_of(path: &str) -> String {
    let (dir, name) = path.rsplit_once('/').unwrap();
    format!("{dir}/_rels/{name}.rels")
}

/// The deck of `deck_with_notes` with its slide's notes relationship written in single quotes and
/// closed by `</Relationship>`, as another writer may give it.
fn deck_with_a_spelled_notes_relationship() -> OpenedPptx {
    let mut opened = deck_with_notes();
    let slide = slide_path(&opened, 0);
    let rels = text_of(&opened, &rels_of(&slide));
    let spelled = spelled_notes_relationship(&rels);
    assert_ne!(rels, spelled, "the notes relationship was rewritten");
    write(&mut opened, &rels_of(&slide), &spelled);
    let reopened = reopened(&mut opened);
    assert_eq!(notes_of(&reopened, 0), "opening notes");
    reopened
}

/// The notesSlide `<Relationship .../>` of `rels` as `<Relationship Type='...' Id='...'
/// Target='...'></Relationship>`, spread over lines.
fn spelled_notes_relationship(rels: &str) -> String {
    let at = rels.find(NOTES_SLIDE_TYPE).expect("a notes relationship");
    let start = rels[..at].rfind("<Relationship").unwrap();
    let end = start + rels[start..].find("/>").unwrap() + 2;
    let element = &rels[start..end];
    let attr = |name: &str| {
        let from = element.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
        let to = from + element[from..].find('"').unwrap();
        element[from..to].to_owned()
    };
    format!(
        "{}<Relationship\n  Type='{}'\n  Id='{}' Target='{}' ></Relationship >{}",
        &rels[..start],
        attr("Type"),
        attr("Id"),
        attr("Target"),
        &rels[end..]
    )
}

#[test]
fn a_notes_relationship_in_single_quotes_and_closed_by_a_tag_is_not_shared_with_the_copy() {
    let mut opened = deck_with_a_spelled_notes_relationship();
    duplicate_slide(&mut opened, 0.0, None).expect("duplicated");
    let copy = slide_path(&opened, 1);
    let copy_rels = opened.archive.read_rels(&copy).unwrap();
    let notes_rels = copy_rels
        .values()
        .filter(|rel| rel.r#type == NOTES_SLIDE_TYPE)
        .count();
    assert_eq!(notes_rels, 1, "{}", text_of(&opened, &rels_of(&copy)));

    assert!(set_slide_notes(&mut opened, 1, "copy notes").unwrap());
    let saved = reopened(&mut opened);
    assert_eq!(notes_of(&saved, 0), "opening notes");
    assert_eq!(notes_of(&saved, 1), "copy notes");
}

#[test]
fn a_cleared_copy_of_a_spelled_notes_relationship_has_no_notes() {
    let mut opened = deck_with_a_spelled_notes_relationship();
    let cleared = DuplicateSlideOptions {
        clear_text: Some(true),
    };
    duplicate_slide(&mut opened, 0.0, Some(&cleared)).expect("duplicated");
    let saved = reopened(&mut opened);
    assert_eq!(
        notes_path_for_slide(&saved.archive, &slide_path(&saved, 1)).unwrap(),
        None
    );
    assert_eq!(notes_of(&saved, 1), "");
    assert_eq!(notes_of(&saved, 0), "opening notes");
}

#[test]
fn a_jump_to_a_slide_in_the_notes_keeps_its_slide() {
    let mut opened = deck_with_notes();
    let source = slide_path(&opened, 0);
    let notes = notes_path_for_slide(&opened.archive, &source)
        .unwrap()
        .unwrap();
    // a slide jump the notes text links to, listed before the notes' own slide
    let xml = text_of(&opened, &notes).replacen(
        "<p:cSld>",
        "<p:cSld><a:hlinkClick r:id=\"rIdJump\" action=\"ppaction://hlinksldjump\"/>",
        1,
    );
    write(&mut opened, &notes, &xml);
    let rels = text_of(&opened, &rels_of(&notes));
    let jump = format!(
        "<Relationship Id=\"rIdJump\" Type=\"{SLIDE_TYPE}\" Target=\"../slides/slide1.xml\"/>"
    );
    let at = rels.find("<Relationship ").unwrap();
    write(
        &mut opened,
        &rels_of(&notes),
        &format!("{}{jump}{}", &rels[..at], &rels[at..]),
    );
    let mut opened = reopened(&mut opened);

    duplicate_slide(&mut opened, 0.0, None).expect("duplicated");
    let saved = reopened(&mut opened);
    let copy = slide_path(&saved, 1);
    let copy_notes = notes_path_for_slide(&saved.archive, &copy)
        .unwrap()
        .unwrap();
    let rels = saved.archive.read_rels(&copy_notes).unwrap();
    let target = |id: &str| {
        rels.values()
            .find(|rel| rel.id == id)
            .map(|rel| resolve_target(&copy_notes, &rel.target))
    };
    assert_eq!(target("rIdJump").as_deref(), Some(source.as_str()));
    let owners: Vec<_> = rels
        .values()
        .filter(|rel| rel.r#type == SLIDE_TYPE && rel.id != "rIdJump")
        .map(|rel| resolve_target(&copy_notes, &rel.target))
        .collect();
    assert_eq!(owners, vec![copy]);
    assert_eq!(notes_of(&saved, 1), "opening notes");
}

#[test]
fn notes_in_another_folder_keep_what_their_relationships_point_at() {
    let mut opened = deck_with_notes();
    let source = slide_path(&opened, 0);
    let notes = notes_path_for_slide(&opened.archive, &source)
        .unwrap()
        .unwrap();
    let moved = "ppt/extra/notes/notesSlide1.xml";
    // the notes part, its relationships and every name of it, one folder deeper elsewhere
    let xml = text_of(&opened, &notes);
    let rels = text_of(&opened, &rels_of(&notes)).replace("\"../", "\"../../");
    opened.archive.entries_mut().delete(&notes);
    opened.archive.entries_mut().delete(&rels_of(&notes));
    write(&mut opened, moved, &xml);
    write(&mut opened, &rels_of(moved), &rels);
    let slide_rels = text_of(&opened, &rels_of(&source)).replace(
        &format!("../{}", &notes["ppt/".len()..]),
        "../extra/notes/notesSlide1.xml",
    );
    write(&mut opened, &rels_of(&source), &slide_rels);
    let types =
        text_of(&opened, "[Content_Types].xml").replace(&format!("/{notes}"), &format!("/{moved}"));
    write(&mut opened, "[Content_Types].xml", &types);
    let mut opened = reopened(&mut opened);
    assert_eq!(
        notes_path_for_slide(&opened.archive, &source)
            .unwrap()
            .as_deref(),
        Some(moved)
    );
    let before: Vec<_> = opened
        .archive
        .read_rels(moved)
        .unwrap()
        .values()
        .filter(|rel| rel.r#type != SLIDE_TYPE)
        .map(|rel| (rel.id.clone(), resolve_target(moved, &rel.target)))
        .collect();
    assert!(!before.is_empty());
    assert!(
        before.iter().all(|(_, part)| opened.archive.has(part)),
        "{before:?}"
    );

    duplicate_slide(&mut opened, 0.0, None).expect("duplicated");
    let saved = reopened(&mut opened);
    let copy = slide_path(&saved, 1);
    let copy_notes = notes_path_for_slide(&saved.archive, &copy)
        .unwrap()
        .unwrap();
    assert_ne!(copy_notes, moved);
    let rels = saved.archive.read_rels(&copy_notes).unwrap();
    let after: Vec<_> = rels
        .values()
        .filter(|rel| rel.r#type != SLIDE_TYPE)
        .map(|rel| (rel.id.clone(), resolve_target(&copy_notes, &rel.target)))
        .collect();
    assert_eq!(after, before);
    let owners: Vec<_> = rels
        .values()
        .filter(|rel| rel.r#type == SLIDE_TYPE)
        .map(|rel| resolve_target(&copy_notes, &rel.target))
        .collect();
    assert_eq!(owners, vec![copy]);
    assert_eq!(notes_of(&saved, 0), "opening notes");
    assert_eq!(notes_of(&saved, 1), "opening notes");
}
