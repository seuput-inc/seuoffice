//! Rebase the editor's cached static form fills after page edits.

use super::super::job_source::{
    ipc_array, ipc_as_array, ipc_as_num, ipc_as_rect, ipc_field, ipc_num,
};
use super::super::pdfium_session::rects_intersect;
use shell_contract::IpcValue;

pub(super) fn resulting_fills(request: &IpcValue, page_count: usize) -> Option<IpcValue> {
    let fills = ipc_field(request, "staticFormFills")?;
    if matches!(fills, IpcValue::Undefined) {
        return None;
    }
    let deleted: Vec<f64> = ipc_array(request, "deletedPages")
        .iter()
        .filter_map(|value| ipc_as_num(Some(value)))
        .collect();
    let keep = |page: &f64| !deleted.contains(page);
    let remaining: Vec<f64> = match ipc_field(request, "pageOrder") {
        Some(IpcValue::Array(order)) => order
            .iter()
            .filter_map(|value| ipc_as_num(Some(value)))
            .filter(keep)
            .collect(),
        _ => (0..page_count)
            .map(|index| index as f64)
            .filter(keep)
            .collect(),
    };
    let mut output = Vec::new();
    for fill in ipc_as_array(Some(fills)) {
        let Some(page) = ipc_num(fill, "pageIndex") else {
            continue;
        };
        let covered = ipc_array(request, "redactions").iter().any(|redaction| {
            ipc_num(redaction, "pageIndex") == Some(page)
                && ipc_as_rect(ipc_field(redaction, "rect"))
                    .zip(ipc_as_rect(ipc_field(fill, "rect")))
                    .is_some_and(|(a, b)| rects_intersect(a, b))
        });
        if covered {
            continue;
        }
        let Some(new_page) = remaining.iter().rposition(|old| *old == page) else {
            continue;
        };
        let IpcValue::Object(entries) = fill else {
            continue;
        };
        let mut copy = entries.clone();
        if let Some((_, value)) = copy.iter_mut().find(|(name, _)| name == "pageIndex") {
            *value = IpcValue::Number(new_page as f64);
        }
        output.push(IpcValue::Object(copy));
    }
    Some(IpcValue::Array(output))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn object(entries: Vec<(&str, IpcValue)>) -> IpcValue {
        IpcValue::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }
    fn rect(x: f64) -> IpcValue {
        IpcValue::Array(vec![
            IpcValue::Number(x),
            IpcValue::Number(0.0),
            IpcValue::Number(x + 1.0),
            IpcValue::Number(1.0),
        ])
    }
    #[test]
    fn redaction_drops_fill_and_page_order_remaps_the_rest() {
        let fill = |page, x| {
            object(vec![
                ("pageIndex", IpcValue::Number(page)),
                ("rect", rect(x)),
            ])
        };
        let request = object(vec![
            (
                "staticFormFills",
                IpcValue::Array(vec![fill(0.0, 0.0), fill(1.0, 2.0)]),
            ),
            ("redactions", IpcValue::Array(vec![fill(0.0, 0.0)])),
            (
                "pageOrder",
                IpcValue::Array(vec![IpcValue::Number(1.0), IpcValue::Number(0.0)]),
            ),
        ]);
        assert_eq!(
            resulting_fills(&request, 2),
            Some(IpcValue::Array(vec![fill(0.0, 2.0)]))
        );
    }
}
