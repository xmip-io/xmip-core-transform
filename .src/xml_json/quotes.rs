//! A JSON string written with its quotes, or a piece at a time inside them.

use std::io::Write;

use crate::TransformError;
use crate::convert::json_string;
use crate::declaration::CONVERT as NAME;

/// Whether a JSON string is written with its quotes, or inside a string
/// already open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Quotes {
    Both,
    Neither,
}

/// `text` written to `output` as a JSON string through `buffer`, its quotes
/// written where `quotes` says so.
pub(super) fn write_string(
    output: &mut dyn Write,
    buffer: &mut Vec<u8>,
    text: &str,
    quotes: Quotes,
) -> Result<(), TransformError> {
    buffer.clear();
    json_string(buffer, text)?;
    let written = match quotes {
        Quotes::Both => buffer.as_slice(),
        // A JSON string is written between its two quotes, always.
        Quotes::Neither => buffer.strip_circumfix(b"\"", b"\"").unwrap_or_default(),
    };
    output
        .write_all(written)
        .map_err(|failed| TransformError::of_io(NAME, &failed))
}
