//! Message construction from Rust text and displayable values.

macro_rules! native_text {
    ($($piece:expr),* $(,)?) => {{
        let mut out = String::new();
        $(
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{}", $piece));
        )*
        out
    }};
}
pub(crate) use native_text;
