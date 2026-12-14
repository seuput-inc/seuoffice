//! Field, EQ field, SDT and field-balance readers. Every expected value is
//! what the TypeScript of packages/docx-engine/src (parse-fields.ts,
//! eq-field.ts, parse-sdt.ts, field-balance.ts) returned for the same input,
//! printed with `npx tsx` and `JSON.stringify`. The inputs are ASCII, so the
//! byte offsets of the Rust equal the UTF-16 offsets it printed.

use docx_engine::eq_field::eq_field_to_omml;
use docx_engine::field_balance::balance_field_chars;
use docx_engine::fields::{field_label, field_stack_after, tag_attr, toc_level_of};
use docx_engine::parse::text::{eff_to_model, math_size_half_points};
use docx_engine::resolve::{
    ResolveDoc, ResolveParaOptions, resolve_ctx_of, resolve_paragraph_props_xml,
};
use docx_engine::sdt::{SdtRange, parse_sdt_block, sdt_ranges, split_sdt_parts};
use jscompat::JsNum;

#[test]
fn eq_fraction_and_depth_limit() {
    let fraction = eq_field_to_omml(r"EQ \f(1,2)").expect("an EQ field");
    assert_eq!(fraction.text, "1/2");
    assert_eq!(
        fraction.omml,
        r#"<m:oMath><m:f><m:num><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t xml:space="preserve">1</m:t></m:r></m:num><m:den><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t xml:space="preserve">2</m:t></m:r></m:den></m:f></m:oMath>"#
    );
    let nested = |depth: usize| format!("EQ {}x{}", r"\r(".repeat(depth), ")".repeat(depth));
    let deepest = eq_field_to_omml(&nested(64)).expect("64 levels lay out");
    assert_eq!(
        deepest.text,
        format!("{}x{}", "\u{221A}(".repeat(64), ")".repeat(64))
    );
    assert_eq!(eq_field_to_omml(&nested(65)), None);
    // a character switch argument outside the BMP is half a pair: no layout
    assert_eq!(eq_field_to_omml("EQ \\b\\bc\\\u{1F600}(x)"), None);
}

#[test]
fn balance_closes_an_open_begin_and_drops_a_stray_end() {
    assert_eq!(
        balance_field_chars(
            r#"<w:body><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p></w:body>"#
        ),
        r#"<w:body><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:body>"#
    );
    assert_eq!(
        balance_field_chars(
            r#"<w:body><w:p><w:r><w:t>a</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:body>"#
        ),
        "<w:body><w:p><w:r><w:t>a</w:t></w:r></w:p></w:body>"
    );
    let commented = r#"<w:body><!-- <w:r><w:fldChar w:fldCharType="end"/></w:r> --></w:body>"#;
    assert_eq!(balance_field_chars(commented), commented);
}

#[test]
fn nested_controls_keep_their_own_ranges() {
    let nested = r#"<w:sdt><w:sdtContent><w:sdt><w:sdtPr><w:tag w:val="in"/></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt><w:p/></w:sdtContent></w:sdt>"#;
    let range = |open_start, open_end, close_start, close_end| SdtRange {
        open_start,
        open_end,
        close_start,
        close_end,
    };
    assert_eq!(
        sdt_ranges(nested).unwrap(),
        [range(0, 21, 115, 138), range(21, 80, 86, 109)]
    );
    let parts = split_sdt_parts(nested).unwrap().expect("two paragraphs");
    let summary: Vec<_> = parts
        .iter()
        .map(|part| {
            (
                part.name.as_str(),
                part.start,
                part.end,
                part.child_start,
                part.child_end,
                part.chain.len(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [("w:p", 0, 109, 80, 86, 2), ("w:p", 109, 138, 109, 115, 1)]
    );
    let block = parse_sdt_block(nested).unwrap().expect("a paragraph");
    assert_eq!(block.p_xml, "<w:p/>");
    // the outer control has no w:sdtPr of its own and reads the inner one's
    let tags: Vec<_> = block
        .chain
        .iter()
        .map(|level| level.shell.meta.tag.as_str())
        .collect();
    assert_eq!(tags, ["in", "in"]);
}

#[test]
fn field_readers() {
    assert!(tag_attr("<w:p/>", "w:(", "w:val").is_err());
    assert_eq!(
        tag_attr(r#"<w:a{ w:val="b"/>"#, "w:a{", "w:val").ok(),
        Some(None)
    );
    assert_eq!(
        field_label(
            r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:br w:type="page"/></w:r></w:p>"#
        ),
        "Field end marker + page break"
    );
    assert_eq!(
        field_label("<w:p><w:r><w:instrText> stra\u{DF}e x</w:instrText></w:r></w:p>"),
        "Field (STRASSE)"
    );
    assert_eq!(toc_level_of("TOC 9", None), Some(9.0));
    assert_eq!(toc_level_of("toc10", None), None);
    assert_eq!(toc_level_of("TableofFigures", None), Some(1.0));
    assert_eq!(
        field_stack_after(
            r#"<w:fldChar w:fldCharType="end"/><w:fldChar w:fldCharType="separate"/><w:fldChar w:fldCharType="begin"/>"#,
            &[false],
        ),
        [false]
    );
}

/// Mutation 26 of the parity gate: `^<w:fldChar\b` takes any non-word
/// character after the name, here the `<` of a comment opener, so the end
/// closes the begin and nothing is added.
#[test]
fn balance_reads_a_field_char_followed_by_any_non_word_character() {
    let mutated = r#"<w:p><w:pPr><w:pStyle  w:val="Heading1" w:other="x"/></w:pPr><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">REF x</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"&amp;/></w:r><w:r><w:t xml:space="preserve">a</w:t></w:r><w:r><w:fldChar<!-- w:fldCharType="end"/></w:r></w:p>"#;
    assert_eq!(balance_field_chars(mutated), mutated);
    let hyphened = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:fldChar-x w:fldCharType="end"/></w:r></w:p>"#;
    assert_eq!(balance_field_chars(hyphened), hyphened);
    // `\s` is JavaScript's: a vertical tab or a no-break space counts
    assert_eq!(
        balance_field_chars(
            "<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r></w:p\u{B}><w:p><w:r><w:t>x</w:t></w:r></w:p>"
        ),
        "<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p\u{B}><w:p><w:r><w:t>x</w:t></w:r></w:p>"
    );
    assert_eq!(
        balance_field_chars(
            "<w:p\u{A0}w:rsidR=\"1\"><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r></w:p><w:p><w:r><w:t>x</w:t></w:r></w:p>"
        ),
        "<w:p\u{A0}w:rsidR=\"1\"><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p><w:p><w:r><w:t>x</w:t></w:r></w:p>"
    );
    assert_eq!(
        balance_field_chars(
            "<w:p><w:r><w:fldChar w:fldCharType=\"end\"/></w:r><w:r\u{B}><w:fldChar w:fldCharType=\"end\"/></w:r\u{A0}></w:p>"
        ),
        "<w:p></w:p>"
    );
}

/// `<{tag}\b[^>]*\s{name}=(["'])([^"']*)\1`: only the part before the
/// attribute stops at `>`; the quoted value runs on past it, and the tag
/// needs no `>` at all.
#[test]
fn tag_attr_values_run_past_a_closing_bracket() {
    // mutation 118 of the parity gate
    let omml =
        "<m:oMath><m:ctrlPr><w:rPr><w:sz w:val='31<w:x>.5pt'/></w:rPr></m:ctrlPr><'/m:oMath>";
    assert_eq!(
        tag_attr(omml, "w:sz", "w:val").unwrap(),
        Some("31<w:x>.5pt")
    );
    let cases: [(&str, &str, Option<&str>); 9] = [
        (r#"<w:sz w:val="31"/"#, "w:sz", Some("31")),
        (r#"<w:sz w:val="31"#, "w:sz", None),
        (r#"<w:sz a="1"><w:sz w:val="2"/>"#, "w:sz", Some("2")),
        (r#"<w:sz w:val="a w:val='b'"/>"#, "w:sz", Some("b")),
        (r#"<w:sz w:val="a>b"/>"#, "w:sz", Some("a>b")),
        (r#"<w:sz w:val="a>b' w:val="c"/>"#, "w:sz", None),
        ("<w:sz\u{A0}w:val=\"7\"/>", "w:sz", Some("7")),
        (r#"<w:x:a w:val="7"/>"#, "w:x:", Some("7")),
        (r#"<w:x: w:val="7"/><w:x:b w:val="8"/>"#, "w:x:", Some("8")),
    ];
    for (xml, tag, expected) in cases {
        assert_eq!(tag_attr(xml, tag, "w:val").unwrap(), expected, "{xml}");
    }
}

#[test]
fn math_size_reads_a_value_that_runs_past_a_closing_bracket() {
    let ctx = resolve_ctx_of(ResolveDoc::default());
    let eff = resolve_paragraph_props_xml("<w:p/>", &ctx, ResolveParaOptions::default()).unwrap();
    let eff = eff_to_model(&eff).unwrap();
    assert_ne!(eff.mark.size_half_points, JsNum(31.0));
    let omml =
        "<m:oMath><m:ctrlPr><w:rPr><w:sz w:val='31<w:x>.5pt'/></w:rPr></m:ctrlPr><'/m:oMath>";
    assert_eq!(math_size_half_points(omml, &eff).unwrap(), JsNum(31.0));
}
