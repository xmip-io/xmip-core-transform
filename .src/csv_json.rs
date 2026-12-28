//! CSV read as JSON, a record at a time: an array whose items are objects
//! named by the header record's fields, or arrays of the fields where the
//! CSV has no header. Every value is text, as CSV's are. The records are
//! the Foundation's walk (`message::record`), read a piece at a time, so a
//! CSV is never held whole; a record with more or fewer fields than its
//! header names is refused in words, as the CSV contract refuses it, and so
//! is a header naming one field twice, which an object cannot.

use std::io::{Read, Write};

use codec::repeat::repeated;
use message::record::{Delimited, Record, Walked};

use crate::TransformError;
use crate::convert::{CHUNK, json_string};
use crate::declaration::CONVERT as NAME;

fn refused(why: impl std::fmt::Display) -> TransformError {
    TransformError::new(format!("{NAME}: {why}"))
}

/// Write the CSV read from `input`, cut as `delimited` says, to `output`
/// as JSON; its first record names the fields where `header` says so.
///
/// # Errors
/// A record cannot be cut, a field is not UTF-8, the header names a field
/// twice, a record's fields do not match it, or reading or writing failed.
pub(crate) fn convert(
    delimited: Delimited,
    header: bool,
    input: &mut dyn Read,
    output: &mut dyn Write,
) -> Result<(), TransformError> {
    let mut names: Option<Vec<String>> = None;
    let mut written = false;
    // The record written, kept between records and grown to the longest.
    let mut line = Vec::new();
    put(output, b"[")?;
    let walked = delimited.read_records(input, CHUNK, |bytes, record| {
        if record.range.is_empty() {
            return Ok(());
        }
        let fields = fields(delimited, bytes, record)?;
        if header && names.is_none() {
            if let Some(name) = repeated(fields.iter()).and_then(|at| fields.get(at)) {
                return Err(refused(format!(
                    "the header names the field '{name}' twice"
                )));
            }
            names = Some(fields);
            return Ok(());
        }
        line.clear();
        if written {
            line.push(b',');
        }
        match &names {
            Some(names) => named(&mut line, names, &fields, record.number)?,
            None => listed(&mut line, &fields)?,
        }
        written = true;
        put(output, &line)
    });
    match walked {
        Ok(()) => {}
        Err(Walked::Refused(refusal)) => return Err(refusal),
        Err(Walked::Read(failed)) => return Err(TransformError::of_io(NAME, &failed)),
        Err(Walked::Stopped(why, at)) => {
            return Err(refused(format!(
                "the CSV cannot be read: {why} at byte {at}"
            )));
        }
    }
    put(output, b"]")?;
    output
        .flush()
        .map_err(|failed| TransformError::of_io(NAME, &failed))
}

fn put(output: &mut dyn Write, bytes: &[u8]) -> Result<(), TransformError> {
    output
        .write_all(bytes)
        .map_err(|failed| TransformError::of_io(NAME, &failed))
}

/// A record's fields as text, unquoted.
fn fields(
    delimited: Delimited,
    bytes: &[u8],
    record: &Record,
) -> Result<Vec<String>, TransformError> {
    record
        .fields
        .iter()
        .map(|range| {
            let field = bytes.get(range.clone()).ok_or_else(|| {
                refused(format!(
                    "record {} names a field outside the bytes read",
                    record.number
                ))
            })?;
            String::from_utf8(delimited.unquote(field)).map_err(|failed| {
                refused(format!(
                    "record {} holds a field that is not UTF-8: {}",
                    record.number,
                    failed.utf8_error()
                ))
            })
        })
        .collect()
}

fn named(
    line: &mut Vec<u8>,
    names: &[String],
    fields: &[String],
    number: usize,
) -> Result<(), TransformError> {
    if fields.len() != names.len() {
        return Err(refused(format!(
            "record {number} has {} fields where the header names {}",
            fields.len(),
            names.len()
        )));
    }
    line.push(b'{');
    for (index, (name, field)) in names.iter().zip(fields).enumerate() {
        if index > 0 {
            line.push(b',');
        }
        json_string(line, name)?;
        line.push(b':');
        json_string(line, field)?;
    }
    line.push(b'}');
    Ok(())
}

fn listed(line: &mut Vec<u8>, fields: &[String]) -> Result<(), TransformError> {
    line.push(b'[');
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            line.push(b',');
        }
        json_string(line, field)?;
    }
    line.push(b']');
    Ok(())
}
