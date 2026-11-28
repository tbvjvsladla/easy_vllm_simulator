use super::R;
use crate::shell_json::{Field, ShellJson};
use agent_runtime_support::serde_json::Value;
use recipe_runtime::operation_record::Layout;

pub(super) fn copy(value: Option<Field<'_>>) -> ShellJson {
    value.map_or(ShellJson::Native(Value::Null), Field::to_owned_json)
}

pub(super) fn object<const N: usize>(object: Value, captured: [(&str, ShellJson); N]) -> ShellJson {
    let mut output = ShellJson::Native(object);
    for (name, value) in captured {
        output.insert(name, value);
    }
    output
}

pub(super) fn sorted_pretty(document: ShellJson) -> R<String> {
    document.sorted(Layout::Pretty(2))
}

pub(super) fn sorted_preimage(document: ShellJson) -> R<String> {
    document.sorted(Layout::Compact)
}
