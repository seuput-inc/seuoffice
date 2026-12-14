//! Header and footer text box ids come from a counter the TypeScript keeps as
//! module state (`hfTextBoxSeq`), and the TypeScript reads a header part again
//! each time a reference names it: the default header, the first-page header
//! and `hfParts` each give the same boxes new ids. The expected ids are what
//! `parseDocx` of tools/docx-diff/reference/parse.ts returned for the same
//! parts, printed with `npx tsx`. The counter lives as long as the process, so
//! this file holds one test: no other test in its process mints ids.

use docx_engine::parse::drawings::host::NoHost;
use docx_engine::parse::parse_docx_full;
use ooxml_pkg::Package;
use serde_json::Value;

const NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
                  xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                  xmlns:v=\"urn:schemas-microsoft-com:vml\" \
                  xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
                  xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                  xmlns:wps=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A header part named by both the default and the first-page reference,
/// holding a VML text box, an absolutely positioned VML shape with no text
/// (it takes an id that no paragraph shows) and a DrawingML text box.
fn docx() -> Vec<u8> {
    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/><Override PartName=\"/word/footer1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml\"/></Types>".to_owned();
    let package_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"word/document.xml\"/></Relationships>"
    );
    let document_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdH\" Type=\"{REL}/header\" Target=\"header1.xml\"/><Relationship Id=\"rIdF\" Type=\"{REL}/footer\" Target=\"footer1.xml\"/></Relationships>"
    );
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:document {NS}><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:headerReference w:type=\"default\" r:id=\"rIdH\"/><w:headerReference w:type=\"first\" r:id=\"rIdH\"/><w:footerReference w:type=\"default\" r:id=\"rIdF\"/><w:titlePg/></w:sectPr></w:body></w:document>"
    );
    let header = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:hdr {NS}><w:p><w:r><w:t>Header</w:t></w:r><w:r><w:pict><v:shape id=\"s1\" style=\"position:absolute;width:100pt;height:30pt\"><v:textbox><w:txbxContent><w:p><w:r><w:t>vml box</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r><w:r><w:pict><v:rect id=\"s2\" style=\"position:absolute;width:10pt;height:10pt\"/></w:pict></w:r><w:r><w:drawing><wp:anchor behindDoc=\"0\"><wp:positionH relativeFrom=\"page\"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx=\"952500\" cy=\"476250\"/><wp:wrapNone/><wp:docPr id=\"1\" name=\"Box\"/><a:graphic><a:graphicData uri=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\"><wps:wsp><wps:txbx><w:txbxContent><w:p><w:r><w:t>dml box</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p></w:hdr>"
    );
    let footer = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:ftr {NS}><w:p><w:r><w:t>Footer</w:t></w:r></w:p></w:ftr>"
    );
    let package = Package::from_parts([
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", package_rels),
        ("word/_rels/document.xml.rels", document_rels),
        ("word/document.xml", document),
        ("word/header1.xml", header),
        ("word/footer1.xml", footer),
    ]);
    ooxml_pkg::write::generate(&package, 0.0).expect("a package of in-memory files")
}

/// Every `box` with an id in the parsed document, as `path.box=id`, sorted.
fn box_ids(doc: &Value) -> Vec<String> {
    fn walk(value: &Value, path: &str, out: &mut Vec<String>) {
        match value {
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    walk(item, &format!("{path}[{index}]"), out);
                }
            }
            Value::Object(map) => {
                for (key, item) in map {
                    if key == "box"
                        && let Some(id) = item.get("id")
                    {
                        out.push(format!("{path}.box={id}"));
                    }
                    walk(item, &format!("{path}.{key}"), out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(doc, "", &mut out);
    out.sort();
    out
}

#[test]
fn every_read_of_a_header_part_gives_its_text_boxes_new_ids() {
    let bytes = docx();
    let mut rounds = Vec::new();
    for _ in 0..2 {
        let full = parse_docx_full(&bytes, &NoHost).expect("the document parses");
        rounds.push(box_ids(
            &serde_json::to_value(&full).expect("the model is JSON"),
        ));
    }
    assert_eq!(
        rounds,
        [
            [
                ".headerFirst.paras[1].box=4",
                ".headerFirst.paras[2].box=6",
                ".headerParas[1].box=1",
                ".headerParas[2].box=3",
                ".hfParts.rIdH.paras[1].box=7",
                ".hfParts.rIdH.paras[2].box=9",
            ],
            [
                ".headerFirst.paras[1].box=13",
                ".headerFirst.paras[2].box=15",
                ".headerParas[1].box=10",
                ".headerParas[2].box=12",
                ".hfParts.rIdH.paras[1].box=16",
                ".hfParts.rIdH.paras[2].box=18",
            ],
        ]
    );
}
