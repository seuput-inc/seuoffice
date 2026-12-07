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
        .map(|i| &nodes[*i])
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
    if s.chars().all(|c| c.is_alphanumeric() || c == '.') {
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
        .map(|i| &nodes[*i])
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
                .map(|i| &nodes[*i])
                .filter(|c| c.name == "m:mr")
                .map(|r| r
                    .children
                    .iter()
                    .map(|i| linear(nodes, &nodes[*i]))
                    .collect::<Vec<_>>()
                    .join(", "))
                .collect::<Vec<_>>()
                .join("; ")
        ),
        "m:eqArr" => join_tag(nodes, n, "m:e", "; "),
        _ => n
            .children
            .iter()
            .map(|i| linear(nodes, &nodes[*i]))
            .collect(),
    }
}

pub(super) fn omml_to_text(xml: &str) -> String {
    let mut nodes = vec![Node::default()];
    let mut stack = vec![0usize];
    for m in js_regex!(r"</([\w:]+)\s*>|<([\w:]+)([^>]*?)(/?)>|([^<]+)", "g").find_iter(xml) {
        if m.get(1).is_some() {
            if stack.len() > 1 {
                stack.pop();
            }
        } else if let Some(name) = m.get(2) {
            let index = nodes.len();
            nodes.push(Node {
                name: name.to_owned(),
                attrs: m.get(3).unwrap_or("").to_owned(),
                ..Node::default()
            });
            nodes[*stack.last().unwrap()].children.push(index);
            if m.get(4).unwrap_or("").is_empty() {
                stack.push(index);
            }
        } else if let Some(text) = m.get(5) {
            nodes[*stack.last().unwrap()].text.push_str(text);
        }
    }
    linear(&nodes, &nodes[0])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
