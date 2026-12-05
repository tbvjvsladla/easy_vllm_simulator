//! Message construction for text that may hold lone surrogates: `WireText` pieces and plain `&str` pieces joined in
//! order, the way `%`-formatting concatenates them.

use crate::wire_text::WireText;

/// A piece of a message.
pub(crate) trait Piece {
    fn push_onto(&self, out: &mut WireText);
}

impl Piece for str {
    fn push_onto(&self, out: &mut WireText) {
        out.push_str(self);
    }
}

impl Piece for String {
    fn push_onto(&self, out: &mut WireText) {
        out.push_str(self);
    }
}

impl Piece for agent_runtime_support::json::wire::Text<'_> {
    fn push_onto(&self, out: &mut WireText) {
        out.push_text(self);
    }
}

impl<T: Piece + ?Sized> Piece for &T {
    fn push_onto(&self, out: &mut WireText) {
        (**self).push_onto(out);
    }
}

/// Write text and wire fragments into one diagnostic.
macro_rules! cat {
    ($($piece:expr),* $(,)?) => {{
        let mut out = $crate::wire_text::WireText::default();
        $( $crate::repeat_text::Piece::push_onto(&$piece, &mut out); )*
        out
    }};
}
pub(crate) use cat;
