//! Exact open control objects at request and durable evidence boundaries.

use super::pv::{self, V};
use crate::agent_control::pyhelp::WireReadError;
use agent_runtime_support::pyops::{compare, Compare};
use agent_runtime_support::pyvalue::PyValue;
use agent_runtime_support::value_bridge::BridgeErrorKind;
use std::ops::{Deref, DerefMut};

pub(super) const CONTROLS: &str = "/control_variables";
pub(super) const ECHO: &str = "/control_variables_echo";
pub(super) const REQUEST_CONTROLS: &str = "/request/control_variables";
pub(super) const REPORT_ECHO: &str = "/report/control_variables_echo";
pub(super) const INFLIGHT_SCOPE: &str = "/inflight/task_instruction/scope/control_variables";

/// The metadata view retains each control object's presence and type for schema checks.
/// Use the stored value for identity checks and publication involving those objects.
#[derive(Clone, Debug, Default)]
pub struct StoredJson {
    metadata: V,
    controls: Vec<(String, PyValue)>,
}

impl From<V> for StoredJson {
    fn from(metadata: V) -> Self {
        Self {
            metadata,
            controls: Vec::new(),
        }
    }
}

impl Deref for StoredJson {
    type Target = V;

    fn deref(&self) -> &V {
        &self.metadata
    }
}

impl DerefMut for StoredJson {
    fn deref_mut(&mut self) -> &mut V {
        &mut self.metadata
    }
}

impl std::borrow::Borrow<V> for StoredJson {
    fn borrow(&self) -> &V {
        &self.metadata
    }
}

impl StoredJson {
    pub(super) fn read(text: &str, paths: &[&str]) -> Result<Self, WireReadError> {
        Self::decode(text, true, |_| paths.iter().copied())
    }

    pub(crate) fn read_request(text: &str) -> Result<Self, WireReadError> {
        Self::decode(text, false, |_| [CONTROLS])
    }

    pub(super) fn read_echo(text: &str, historical: bool) -> Result<Self, WireReadError> {
        Self::decode(text, historical, |_| [ECHO])
    }

    pub(super) fn read_campaign(text: &str, historical: bool) -> Result<Self, WireReadError> {
        Self::decode(text, historical, |decoded| {
            let mut paths = vec![CONTROLS.to_owned()];
            if let Some(PyValue::List(revisions)) = crate::py::get(decoded, "revisions") {
                paths.extend((0..revisions.len()).map(|i| format!("/revisions/{i}/values")));
            }
            paths
        })
    }

    pub(super) fn read_ledger(text: &str) -> Result<Self, WireReadError> {
        Self::decode(text, true, |decoded| {
            let attempts = match crate::py::get(decoded, "attempts") {
                Some(PyValue::List(attempts)) => attempts.len(),
                _ => 0,
            };
            let mut paths = vec![CONTROLS.into(), INFLIGHT_SCOPE.into()];
            for index in 0..attempts {
                paths.push(format!("/attempts/{index}{ECHO}"));
                paths.push(format!(
                    "/attempts/{index}/task_instruction/scope{CONTROLS}"
                ));
            }
            paths
        })
    }

    fn decode<P: AsRef<str>, I: IntoIterator<Item = P>>(
        text: &str,
        allow_infinity: bool,
        paths: impl FnOnce(&PyValue) -> I,
    ) -> Result<Self, WireReadError> {
        if let Some(value) = crate::bb::native_json(text) {
            return Ok(value.into());
        }
        let mut decoded =
            agent_runtime_support::pyjson::loads(text).map_err(WireReadError::Syntax)?;
        let error = match V::try_from(&decoded) {
            Ok(value) => return Ok(value.into()),
            Err(error) => error,
        };
        if !(matches!(error.kind, BridgeErrorKind::IntOutOfRange { .. })
            || allow_infinity && matches!(error.kind, BridgeErrorKind::NonFiniteFloat))
        {
            return Err(WireReadError::Value(error));
        }
        let mut controls = Vec::new();
        for path in paths(&decoded) {
            let Some(value) = field_mut(&mut decoded, path.as_ref()) else {
                continue;
            };
            if matches!(value, PyValue::Dict(_))
                && V::try_from(&*value).is_err()
                && exact_control(value, allow_infinity)
            {
                let exact = std::mem::replace(value, PyValue::Dict(Default::default()));
                controls.push((path.as_ref().into(), exact));
            }
        }
        let metadata = V::try_from(&decoded).map_err(WireReadError::Value)?;
        Ok(Self { metadata, controls })
    }

    pub(super) fn exact(&self, path: &str) -> Option<&PyValue> {
        self.controls
            .iter()
            .find(|(key, _)| key == path)
            .map(|(_, value)| value)
    }

    pub(super) fn is_native(&self) -> bool {
        self.controls.is_empty()
    }

    pub(super) fn truthy(&self) -> bool {
        self.exact("").map_or_else(|| pv::truthy(self), PyValue::is_truthy)
    }

    /// Select the public scalar fields of a campaign revision.
    pub(super) fn campaign_axis(&self) -> Self {
        if let Some(PyValue::Dict(values)) = self.exact("") {
            let mut axis = agent_runtime_support::pyvalue::PyDict::new();
            for (key, value) in values.iter() {
                if !key.to_utf8().expect("stored key is UTF-8").starts_with('_')
                    && !matches!(value, PyValue::Dict(_) | PyValue::List(_))
                {
                    axis.insert(key.clone(), value.clone());
                }
            }
            let exact = PyValue::Dict(axis);
            return match V::try_from(&exact) {
                Ok(native) => native.into(),
                Err(_) => Self {
                    metadata: pv::empty(),
                    controls: vec![(String::new(), exact)],
                },
            };
        }
        V::Object(
            pv::entries(self)
                .filter(|(key, value)| !key.starts_with('_') && !value.is_object() && !value.is_array())
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )
        .into()
    }

    pub(super) fn require_fresh_controls(&self) -> crate::sysexit::Res<()> {
        if self.exact("").is_some_and(|value| !exact_control(value, false)) {
            return Err(crate::sysexit::Exit::msg(
                "[relay] STOP: campaign controls for a new dispatch must be valid JSON",
            ));
        }
        Ok(())
    }

    pub(super) fn set_controls(&mut self, controls: &Self) {
        pv::set(self, "control_variables", controls.metadata.clone());
        self.copy_exact(CONTROLS, controls, "");
    }

    pub(super) fn subtree(&self, path: &str) -> Self {
        let metadata = self.metadata.pointer(path).cloned().unwrap_or(V::Null);
        let controls = self
            .controls
            .iter()
            .filter_map(|(key, value)| {
                let suffix = key.strip_prefix(path)?;
                (suffix.is_empty() || suffix.starts_with('/'))
                    .then(|| (suffix.into(), value.clone()))
            })
            .collect();
        Self { metadata, controls }
    }

    pub(crate) fn copy_exact(&mut self, path: &str, source: &Self, source_path: &str) {
        self.remove_exact(path);
        if let Some(exact) = source.exact(source_path) {
            self.controls.push((path.into(), exact.clone()));
        }
    }

    pub(super) fn move_exact(&mut self, source: &str, destination: String) {
        if let Some((key, _)) = self.controls.iter_mut().find(|(key, _)| key == source) {
            *key = destination;
        }
    }

    pub(super) fn remove_exact(&mut self, path: &str) {
        self.controls.retain(|(key, _)| key != path);
    }

    pub(super) fn equals(&self, other: &Self) -> bool {
        if self.is_native() && other.is_native() {
            pv::eq(self, other)
        } else {
            legacy_eq(&self.as_legacy(), &other.as_legacy())
        }
    }

    pub(super) fn as_legacy(&self) -> PyValue {
        let mut value = PyValue::from(&self.metadata);
        for (path, exact) in &self.controls {
            // Attachments come from a decoded object or a copy of an object in a published record.
            *field_mut(&mut value, path).expect("stored control object has a metadata location") =
                exact.clone();
        }
        value
    }

    pub(super) fn sorted_pretty(&self) -> String {
        if self.is_native() {
            pv::dumps_sorted_pretty(self)
        } else {
            crate::py::dumps_pretty(&crate::py::sorted_legacy(&self.as_legacy()))
        }
    }

    pub(super) fn pretty(&self) -> String {
        if self.is_native() {
            pv::dumps_pretty(self)
        } else {
            crate::py::dumps_pretty(&self.as_legacy())
        }
    }

    pub(crate) fn sorted_spaced(&self) -> String {
        if self.is_native() {
            crate::agent_control::pyhelp::dumps_sorted_unicode(self)
        } else {
            crate::py::dumps_unicode(&crate::py::sorted_legacy(&self.as_legacy()))
        }
    }

    pub(super) fn spaced(&self) -> String {
        if self.is_native() {
            pv::dumps_u(self)
        } else {
            crate::py::dumps_unicode(&self.as_legacy())
        }
    }

    pub(crate) fn request_digest(&self) -> String {
        crate::provider_codex_cli::canonical_request_digest(&self.canonical_request())
    }

    /// Sorted, compact UTF-8 bytes used as the provider request digest preimage.
    pub fn canonical_request(&self) -> String {
        if self.is_native() {
            pv::dumps_sorted_tight_u(self)
        } else {
            let mut text = String::new();
            write_tight(&crate::py::sorted_legacy(&self.as_legacy()), &mut text);
            text
        }
    }
}

// Same compact UTF-8 layout as the historic provider digest. Reuse the
// legacy scalar writer for numbers, escaping and nonfinite spellings.
fn write_tight(value: &PyValue, text: &mut String) {
    match value {
        PyValue::Dict(map) => {
            text.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                write_tight(&PyValue::Str(key.clone()), text);
                text.push(':');
                write_tight(item, text);
            }
            text.push('}');
        }
        PyValue::List(items) => {
            text.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                write_tight(item, text);
            }
            text.push(']');
        }
        scalar => text.push_str(&crate::py::dumps_unicode(scalar)),
    }
}

fn field_mut<'a>(mut value: &'a mut PyValue, path: &str) -> Option<&'a mut PyValue> {
    for key in path.split('/').skip(1) {
        value = match value {
            PyValue::Dict(map) => map.get_mut(key)?,
            PyValue::List(items) => items.get_mut(key.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(value)
}

fn exact_control(value: &PyValue, allow_infinity: bool) -> bool {
    match value {
        PyValue::Dict(map) => map
            .iter()
            .all(|(key, item)| key.to_utf8().is_some() && exact_control(item, allow_infinity)),
        PyValue::List(items) => items.iter().all(|item| exact_control(item, allow_infinity)),
        PyValue::Float(number) => number.is_finite() || allow_infinity && number.is_infinite(),
        PyValue::Str(text) => text.to_utf8().is_some(),
        PyValue::Int(_) | PyValue::Bool(_) | PyValue::None => true,
        _ => false,
    }
}

// The original recovery comparison uses numeric equality across int, bool and float,
// including arbitrary-precision ints. Canonical encoding has a separate byte contract.
fn legacy_eq(a: &PyValue, b: &PyValue) -> bool {
    match (a, b) {
        (PyValue::List(a), PyValue::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| legacy_eq(a, b))
        }
        (PyValue::Dict(a), PyValue::Dict(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.iter().any(|(other, b)| key == other && legacy_eq(a, b)))
        }
        (PyValue::Bool(_) | PyValue::Int(_) | PyValue::Float(_), _) => {
            compare(Compare::LessEqual, a, b).unwrap_or(false)
                && compare(Compare::GreaterEqual, a, b).unwrap_or(false)
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_controls_keep_exact_numbers_and_native_metadata() {
        let text = r#"{"sandbox_mode":"read-only","control_variables":{"nested":[18446744073709551616,-9223372036854775809,Infinity]}}"#;
        let request = StoredJson::read(text, &[CONTROLS]).unwrap();
        assert_eq!(request["sandbox_mode"], "read-only");
        assert_eq!(
            request.canonical_request(),
            r#"{"control_variables":{"nested":[18446744073709551616,-9223372036854775809,Infinity]},"sandbox_mode":"read-only"}"#
        );
        let changed = text.replace("18446744073709551616", "18446744073709551617");
        assert!(!request.equals(&StoredJson::read(&changed, &[CONTROLS]).unwrap()));

        let native = StoredJson::read(
            r#"{"control_variables":{"n":18446744073709551615}}"#,
            &[CONTROLS],
        )
        .unwrap();
        assert!(native.is_native());
        assert_eq!(native["control_variables"]["n"].as_u64(), Some(u64::MAX));
    }

    #[test]
    fn fresh_requests_preserve_wide_controls_and_reject_unrepresentable_metadata() {
        let input = r#"{"control_variables":{"n":[18446744073709551616,-9223372036854775809]},"target":{"role":"main"}}"#;
        let request = StoredJson::read_request(input).unwrap();
        assert_eq!(request.canonical_request(), input);
        assert_eq!(request["target"]["role"], "main");
        let adjacent = input.replace("18446744073709551616", "18446744073709551617");
        let adjacent = StoredJson::read_request(&adjacent).unwrap();
        assert!(!request.equals(&adjacent));

        for invalid in [
            input.replace("-9223372036854775809", "Infinity"),
            input.replace("-9223372036854775809", r#""\ud800""#),
            input.replace(r#""role":"main""#, r#""role":18446744073709551616"#),
        ] {
            assert!(StoredJson::read_request(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn only_historical_control_objects_can_carry_exceptional_numbers() {
        for text in [
            r#"{"control_variables":{"nested":[Infinity,NaN]}}"#,
            r#"{"control_variables":{"nested":[18446744073709551616,"\ud800"]}}"#,
            r#"{"control_variables":{"\ud800":18446744073709551616}}"#,
            r#"{"control_variables":Infinity}"#,
            r#"{"target":{"work_dir":Infinity},"control_variables":{"n":18446744073709551616}}"#,
        ] {
            assert!(StoredJson::read(text, &[CONTROLS]).is_err(), "{text}");
        }
    }
}
