//! Metric-compatible substitute candidates, in order of preference.
pub fn candidates(family: &str, base: &str) -> &'static [&'static str] {
    fn lookup(name: &str) -> Option<&'static [&'static str]> {
        let compact: String = name
            .to_lowercase()
            .chars()
            .filter(|&c| !jscompat::is_js_space(c) && c != '-' && c != '_')
            .collect();
        match compact.as_str() {
            "timesroman" | "times" | "timesnewroman" | "timesnewromanps" | "timesnewromanpsmt"
            | "nimbusromno9l" | "nimbusromanno9l" | "nimbusroman" | "liberationserif" | "tinos"
            | "thorndale" | "cgtimes" => Some(&[
                "Times New Roman",
                "Liberation Serif",
                "Tinos",
                "Nimbus Roman",
                "Nimbus Roman No9 L",
                "Times",
                "FreeSerif",
                "DejaVu Serif",
            ]),
            "helvetica" | "helveticaworld" | "helveticalt" | "helveticaltstd" | "nimbussansl"
            | "nimbussans" => Some(&[
                "Helvetica",
                "Arial",
                "Liberation Sans",
                "Arimo",
                "Nimbus Sans",
                "Nimbus Sans L",
                "Helvetica Neue",
                "FreeSans",
                "DejaVu Sans",
            ]),
            "arial" | "arialmt" | "liberationsans" | "arimo" | "albany" => Some(&[
                "Arial",
                "Liberation Sans",
                "Arimo",
                "Helvetica",
                "Nimbus Sans",
                "FreeSans",
            ]),
            "helveticaneue" | "helveticaneuelt" | "helveticaneueltstd" => Some(&[
                "Helvetica Neue",
                "Helvetica",
                "Arial",
                "Liberation Sans",
                "Arimo",
            ]),
            "courier" | "couriernew" | "courierstd" | "nimbusmonl" | "nimbusmonol"
            | "nimbusmono" | "nimbusmonops" | "liberationmono" | "cousine" | "cumberland" => {
                Some(&[
                    "Courier New",
                    "Liberation Mono",
                    "Cousine",
                    "Nimbus Mono PS",
                    "Nimbus Mono L",
                    "Courier",
                    "DejaVu Sans Mono",
                ])
            }
            _ => None,
        }
    }
    lookup(family).or_else(|| lookup(base)).unwrap_or_default()
}

use super::Result;
use std::collections::HashMap;
pub type SpanInput = (String, Option<f64>, Option<f64>);

/// Keep positive display tracking but drop tiny metric corrections that
/// belong to the source face. Negative tracking still prevents reflow.
pub fn substitutions(
    spans: Vec<SpanInput>,
    installed: impl Fn(&str) -> Result<bool>,
    normalize: impl Fn(&str) -> Result<String>,
) -> Result<Vec<(String, bool)>> {
    let resolve = |family: &str| -> Result<String> {
        if family.is_empty() || installed(family)? {
            return Ok(family.to_owned());
        }
        let base = crate::extract::fonts::strip(family);
        if base != family && installed(&base)? {
            return Ok(base);
        }
        for &name in candidates(&normalize(family)?, &normalize(&base)?) {
            if installed(name)? {
                return Ok(name.to_owned());
            }
        }
        Ok(family.to_owned())
    };
    let mut memo = HashMap::<String, String>::new();
    let mut out = Vec::new();
    for (family, size, spacing) in spans {
        let name = if let Some(name) = memo.get(&family) {
            name.clone()
        } else {
            let name = resolve(&family)?;
            memo.insert(family.clone(), name.clone());
            name
        };
        let drop = name != family
            && spacing
                .zip(size)
                .is_some_and(|(n, pt)| n > 0. && n <= 0.01 * pt);
        out.push((name, drop));
    }
    Ok(out)
}
