//! Baseline from the TypeScript importer at 32a752a30. The archive contains
//! distinct inputs from its conversion tests (including seeded mutations).
//! Repository fixtures are also exercised directly so changes cannot go unnoticed.
use ooxml_pkg::read_entries;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn outcome(input: &[u8]) -> Value {
    let converted = match doc_converter::convert(input, 0.0) {
        Ok(result) => result,
        Err(code) => return json!({"error": code}),
    };
    if input == converted.docx {
        return json!({"passthrough": true, "warnings": converted.warnings});
    }
    // Hash the actual uncompressed parts in name order. Only the wall clock
    // was fixed to Unix epoch in the reference. Include all media and rels.
    let mut parts = read_entries(&converted.docx).unwrap();
    parts.sort_by(|a, b| a.raw_name.cmp(&b.raw_name));
    let mut hash = Sha256::new();
    for part in parts.into_iter().filter(|p| !p.is_dir) {
        hash.update(part.raw_name);
        hash.update([0]);
        hash.update(part.content.unwrap());
        hash.update([0]);
    }
    json!({"sha256": format!("{:x}", hash.finalize()), "warnings": converted.warnings})
}

#[test]
fn legacy_conversion_corpus() {
    let mut reference: std::collections::BTreeMap<String, Value> =
        serde_json::from_str(include_str!("conversion-cases.json")).unwrap();
    for entry in read_entries(include_bytes!("conversion-cases.zip")).unwrap() {
        let name = String::from_utf8(entry.raw_name).unwrap();
        assert_eq!(
            outcome(&entry.content.unwrap()),
            reference.remove(&name).unwrap(),
            "{name}"
        );
    }
    for (name, expected) in reference {
        let path = std::path::Path::new("../..").join(&name);
        assert_eq!(outcome(&std::fs::read(path).unwrap()), expected, "{name}");
    }
}
