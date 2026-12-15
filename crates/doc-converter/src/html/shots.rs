use super::*;

// Resolve shots by path, not a copied node. A browser can discover an
// overhang during capture and must correct the original measurement in the IR.
fn visit(node: &V, path: &mut Vec<V>, out: &mut Vec<V>) -> Result<(), String> {
    if node.b("shotId")
        && (node.b("inlineImage") || matches!(node.s("type"), "image" | "floatimg" | "pagebg"))
    {
        let id = node.s("shotId");
        if id.is_empty()
            || id.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err("invalid_ir".into());
        }
        if out.len() >= 4096 {
            return Err("limits_exceeded".into());
        }
        out.push(json!(path));
    }
    for key in ["runs", "items", "children", "cells", "rows"] {
        for (index, kid) in node.a(key).iter().enumerate() {
            path.push(json!(key));
            path.push(json!(index));
            visit(kid, path, out)?;
            path.pop();
            path.pop();
        }
    }
    Ok(())
}

pub(super) fn collect(ir: &[V]) -> Result<V, String> {
    let mut out = Vec::new();
    for (index, node) in ir.iter().enumerate() {
        visit(node, &mut vec![json!(index)], &mut out)?;
    }
    Ok(V::Array(out))
}
