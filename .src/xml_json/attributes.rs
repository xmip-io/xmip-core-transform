//! A start tag's attributes as the members they are written as.

use std::borrow::Cow;

use codec::repeat::repeated;
use codec::xml::Tag;

use super::refused;
use crate::TransformError;

/// A start tag's attributes, each name as written and each value read as
/// XML reads it, borrowed from the tag where it needed no reading. One given
/// twice is refused: it would be a member given twice.
pub(super) fn attributes<'a>(
    tag: &Tag<'a>,
) -> Result<Vec<(&'a str, Cow<'a, str>)>, TransformError> {
    let read: Vec<(&str, Cow<'_, str>)> = tag
        .attributes()
        .map(|written| {
            let written = written.map_err(|failed| refused(format!("an attribute: {failed}")))?;
            let value = codec::xml::attribute_value(written.value)
                .map_err(|failed| refused(format!("an attribute's value: {failed}")))?;
            Ok((written.name, value))
        })
        .collect::<Result<_, TransformError>>()?;
    match repeated(read.iter().map(|(name, _)| *name)).and_then(|at| read.get(at)) {
        Some((name, _)) => Err(refused(format!(
            "the element '{}' is given the attribute '{name}' twice",
            tag.name()
        ))),
        None => Ok(read),
    }
}
