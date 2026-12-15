//! Linear OMML fallback for older slide readers. The shell parser's node
//! arena is bounded here before walking the formula on the WASM stack.
use jscompat::js_regex;

#[derive(Default)]
struct Node {
    name: String,
    attrs: String,
    text: String,
    children: Vec<usize>,
}

fn child<'a>(nodes: &'a [Node], node: &Node, name: &str) -> Option<&'a Node> {
    node.children
        .iter()
        .filter_map(|i| nodes.get(*i))
        .find(|n| n.name == name)
}
fn attr(node: Option<&Node>) -> Option<&str> {
    node.and_then(|n| {
        js_regex!(r#"\bm:val="([^"]*)""#)
            .exec(&n.attrs)
            .and_then(|m| m.get(1))
    })
}
fn group(s: String) -> String {
    if s.is_empty() || js_regex!(r"^[\p{L}\p{N}.]+$", "u").test(&s) {
        s
    } else {
        format!("({s})")
    }
}
fn pr_attr<'a>(nodes: &'a [Node], n: &Node, pr: &str, tag: &str) -> Option<&'a str> {
    attr(child(nodes, n, pr).and_then(|p| child(nodes, p, tag)))
}

fn join_tag(nodes: &[Node], n: &Node, tag: &str, sep: &str) -> String {
    n.children
        .iter()
        .filter_map(|i| nodes.get(*i))
        .filter(|c| c.name == tag)
        .map(|c| linear(nodes, c))
        .collect::<Vec<_>>()
        .join(sep)
}

fn linear(nodes: &[Node], n: &Node) -> String {
    let part = |name| {
        child(nodes, n, name)
            .map(|c| linear(nodes, c))
            .unwrap_or_default()
    };
    const PR_TAGS: &str = "m:rPr m:ctrlPr m:fPr m:sSupPr m:sSubPr m:sSubSupPr m:radPr m:dPr \
        m:naryPr m:accPr m:barPr m:mPr m:funcPr m:limLowPr m:limUppPr m:boxPr m:borderBoxPr \
        m:groupChrPr m:eqArrPr m:oMathParaPr";
    match n.name.as_str() {
        "m:t" => [
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&apos;", "'"),
            ("&amp;", "&"),
        ]
        .into_iter()
        .fold(n.text.clone(), |s, (a, b)| s.replace(a, b)),
        tag if PR_TAGS.split(' ').any(|p| p == tag) => String::new(),
        "m:f" => format!("{}/{}", group(part("m:num")), group(part("m:den"))),
        "m:sSup" => format!("{}^{}", part("m:e"), group(part("m:sup"))),
        "m:sSub" => format!("{}_{}", part("m:e"), group(part("m:sub"))),
        "m:sSubSup" => format!(
            "{}_{}^{}",
            part("m:e"),
            group(part("m:sub")),
            group(part("m:sup"))
        ),
        "m:sPre" => format!(
            "{}{}{}",
            group(part("m:sub")),
            group(part("m:sup")),
            part("m:e")
        ),
        "m:rad" => format!("{}√({})", part("m:deg"), part("m:e")),
        "m:d" => {
            let pr = child(nodes, n, "m:dPr");
            let delim = |tag, def| {
                pr.and_then(|p| child(nodes, p, tag))
                    .map(|p| attr(Some(p)).unwrap_or(""))
                    .unwrap_or(def)
            };
            format!(
                "{}{}{}",
                delim("m:begChr", "("),
                join_tag(nodes, n, "m:e", ", "),
                delim("m:endChr", ")")
            )
        }
        "m:nary" => {
            let chr = pr_attr(nodes, n, "m:naryPr", "m:chr").unwrap_or("∫");
            let opt = |tag, pfx| {
                let s = part(tag);
                if s.is_empty() {
                    String::new()
                } else {
                    format!("{pfx}{}", group(s))
                }
            };
            format!(
                "{chr}{}{} {}",
                opt("m:sub", "_"),
                opt("m:sup", "^"),
                part("m:e")
            )
        }
        "m:func" => format!("{} {}", part("m:fName"), part("m:e")),
        "m:limLow" => format!("{}_{}", part("m:e"), group(part("m:lim"))),
        "m:limUpp" => format!("{}^{}", part("m:e"), group(part("m:lim"))),
        "m:bar" => format!(
            "{}{}",
            part("m:e"),
            if pr_attr(nodes, n, "m:barPr", "m:pos") == Some("bot") {
                '\u{0332}'
            } else {
                '\u{0304}'
            }
        ),
        "m:acc" => format!(
            "{}{}",
            part("m:e"),
            pr_attr(nodes, n, "m:accPr", "m:chr").unwrap_or("\u{0304}")
        ),
        "m:m" => format!(
            "[{}]",
            n.children
                .iter()
                .filter_map(|i| nodes.get(*i))
                .filter(|c| c.name == "m:mr")
                .map(|r| r
                    .children
                    .iter()
                    .filter_map(|i| nodes.get(*i))
                    .map(|n| linear(nodes, n))
                    .collect::<Vec<_>>()
                    .join(", "))
                .collect::<Vec<_>>()
                .join("; ")
        ),
        "m:eqArr" => join_tag(nodes, n, "m:e", "; "),
        _ => n
            .children
            .iter()
            .filter_map(|i| nodes.get(*i))
            .map(|n| linear(nodes, n))
            .collect(),
    }
}

pub(super) fn omml_to_text(xml: &str) -> Result<String, String> {
    if xml.len() > 2 * 1024 * 1024 {
        return Err("equation too large".into());
    }
    let mut nodes = vec![Node::default()];
    let mut stack = vec![0usize];
    for m in js_regex!(r"</([\w:]+)\s*>|<([\w:]+)([^>]*?)(/?)>|([^<]+)", "g").find_iter(xml) {
        if m.get(1).is_some() {
            if stack.len() > 1 {
                stack.pop();
            }
        } else if let Some(name) = m.get(2) {
            if nodes.len() >= 65_536 || stack.len() >= 64 {
                return Err("equation exceeds node or depth limit".into());
            }
            let index = nodes.len();
            nodes.push(Node {
                name: name.to_owned(),
                attrs: m.get(3).unwrap_or("").to_owned(),
                ..Node::default()
            });
            stack
                .last()
                .and_then(|idx| nodes.get_mut(*idx))
                .ok_or("invalid OMML tree")?
                .children
                .push(index);
            if m.get(4).unwrap_or("").is_empty() {
                stack.push(index);
            }
        } else if let Some(text) = m.get(5) {
            stack
                .last()
                .and_then(|idx| nodes.get_mut(*idx))
                .ok_or("invalid OMML tree")?
                .text
                .push_str(text);
        }
    }
    Ok(linear(&nodes, nodes.first().ok_or("empty OMML tree")?)
        .split(jscompat::is_js_space)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" "))
}

pub fn equation(inner: &str, latex: &str) -> Result<serde_json::Value, String> {
    const M_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    if inner.len() > 2 * 1024 * 1024 || latex.len() > 2 * 1024 * 1024 {
        return Err("equation too large".into());
    }
    let math = format!("<m:oMath xmlns:m=\"{M_NS}\">{inner}</m:oMath>");
    let linear = omml_to_text(&math)?;
    let label = if linear.is_empty() {
        jscompat::trim(latex).to_owned()
    } else {
        linear
    };
    let escaped = label
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let raw = format!(
        "<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"><mc:Choice xmlns:a14=\"http://schemas.microsoft.com/office/drawing/2010/main\" Requires=\"a14\"><a14:m><m:oMathPara xmlns:m=\"{M_NS}\"><m:oMathParaPr><m:jc m:val=\"centerGroup\"/></m:oMathParaPr>{math}</m:oMathPara></a14:m></mc:Choice><mc:Fallback><a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>{escaped}</a:t></a:r></mc:Fallback></mc:AlternateContent>"
    );
    Ok(serde_json::json!({"text":label,"rawXml":raw}))
}
