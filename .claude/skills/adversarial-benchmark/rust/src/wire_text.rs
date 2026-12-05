//! Text at JSON, diagnostic and OS byte boundaries.

use agent_runtime_support::encoding::EncodeError;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::text::{is_space_point, LegacyContractText};
use role_contract::pyprofile::{EncodeFailure, Encoding, Errors};

pub type WireText = Text<'static>;

pub fn wire_text(text: &str) -> WireText {
    text.to_owned().into()
}

pub fn os_text(bytes: &[u8]) -> WireText {
    Text::from_os_bytes(bytes).into_owned()
}

pub(crate) fn encode_profiled(
    text: &Text<'_>,
    encoding: Encoding,
    errors: Errors,
) -> Result<Vec<u8>, EncodeFailure> {
    role_contract::pyprofile::encode_stream(&text.clone().into(), encoding, errors)
}

pub(crate) fn push_owner_frame(out: &mut WireText, frame: &role_contract::topology::Frame) {
    let mut rendered = LegacyContractText::default();
    role_contract::topology_cli::push_frame(&mut rendered, frame);
    out.push_text(&(&rendered).into());
}

pub trait WireTextExt {
    fn to_utf8(&self) -> Option<String>;
    fn os_bytes(&self) -> Result<Vec<u8>, EncodeError>;
    fn to_backslashreplace_bytes(&self) -> Vec<u8>;
    fn matches_text(&self, text: &str) -> bool;
    fn code_point_len(&self) -> usize;
    fn is_blank(&self) -> bool;
    fn strip(&self) -> WireText;
    fn push_wire_point(&mut self, point: u32);
    fn ends_with_code_point(&self, point: u32) -> bool;
    fn write_json(&self, out: &mut WireText, ascii: bool);
}

impl WireTextExt for Text<'_> {
    fn to_utf8(&self) -> Option<String> {
        self.as_str().map(str::to_owned)
    }

    fn os_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        self.to_os_bytes().map(std::borrow::Cow::into_owned)
    }

    fn to_backslashreplace_bytes(&self) -> Vec<u8> {
        self.to_string().into_bytes()
    }

    fn matches_text(&self, text: &str) -> bool {
        self.as_str() == Some(text)
    }

    fn code_point_len(&self) -> usize {
        self.code_points().count()
    }

    fn is_blank(&self) -> bool {
        self.code_points().all(is_space_point)
    }

    fn strip(&self) -> WireText {
        if let Some(text) = self.as_str() {
            return wire_text(text.trim_matches(agent_runtime_support::text::is_space));
        }
        let points: Vec<_> = self.code_points().collect();
        let start = points.iter().position(|&point| !is_space_point(point));
        let end = points.iter().rposition(|&point| !is_space_point(point));
        match (start, end) {
            (Some(start), Some(end)) => Text::from_code_points(points[start..=end].to_vec()),
            _ => WireText::default(),
        }
    }

    fn push_wire_point(&mut self, point: u32) {
        self.extend_code_points(std::iter::once(point));
    }

    fn ends_with_code_point(&self, point: u32) -> bool {
        self.code_points().last() == Some(point)
    }

    fn write_json(&self, out: &mut WireText, ascii: bool) {
        out.push_json_string(self, ascii);
    }
}
