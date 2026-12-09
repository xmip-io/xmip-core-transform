//! JSON written as CSV, a record at a time, the reverse of `csv_json`: an
//! array whose items are flat objects, written in the columns a step names
//! or the first object's members in their order, with a header record
//! where the step says so; or an array of arrays, each a record. A member
//! no column names, and a value a field cannot hold — an object or an
//! array — is refused in words, never dropped.
//!
//! The JSON is read through `serde_json`'s reader one item at a time: what
//! is held is one record.

use std::borrow::Cow;
use std::fmt;
use std::io::{BufRead, Write};

use message::record::Delimited;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::TransformError;
use crate::declaration::CONVERT as NAME;

/// What the step says of the CSV written.
pub(crate) struct Columns<'a> {
    pub delimited: Delimited,
    pub header: bool,
    /// The columns, in order; the first object's members where none.
    pub named: Option<&'a [String]>,
}

/// Write the JSON read from `input` to `output` as CSV.
///
/// # Errors
/// The JSON is not an array of flat objects or of arrays, a member names
/// no column, or reading or writing failed.
pub(crate) fn convert(
    columns: &Columns<'_>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<(), TransformError> {
    let mut reading = serde_json::Deserializer::from_reader(input);
    let mut records = Records {
        delimited: columns.delimited,
        header: columns.header,
        named: columns.named.map(Cow::Borrowed),
        output,
        line: Vec::new(),
        number: 0,
    };
    (&mut records)
        .deserialize(&mut reading)
        .and_then(|()| reading.end())
        .map_err(|failed| TransformError::new(format!("{NAME}: {failed}")))?;
    records
        .output
        .flush()
        .map_err(|failed| TransformError::of_io(NAME, &failed))
}

struct Records<'a, 'c> {
    delimited: Delimited,
    header: bool,
    /// The columns the step names, or the first object's members once it
    /// is read.
    named: Option<Cow<'c, [String]>>,
    output: &'a mut dyn Write,
    /// The record written, kept between records.
    line: Vec<u8>,
    number: usize,
}

/// One record of `fields` written as `delimited` cuts it, through `line`.
fn write<'f, E: de::Error>(
    delimited: Delimited,
    line: &mut Vec<u8>,
    output: &mut dyn Write,
    fields: impl IntoIterator<Item = &'f str>,
) -> Result<(), E> {
    line.clear();
    delimited.write_record(fields.into_iter().map(str::as_bytes), line);
    output
        .write_all(line)
        .map_err(|failed| E::custom(format!("the CSV could not be written: {failed}")))
}

impl Records<'_, '_> {
    fn row<E: de::Error>(&mut self, row: Row) -> Result<(), E> {
        self.number += 1;
        let Self {
            delimited,
            header,
            named,
            output,
            line,
            number,
        } = self;
        let output: &mut dyn Write = &mut **output;
        match row {
            Row::Listed(fields) => {
                write(*delimited, line, output, fields.iter().map(String::as_str))
            }
            Row::Named(members) => {
                let names = named.get_or_insert_with(|| {
                    Cow::Owned(members.iter().map(|(name, _)| name.clone()).collect())
                });
                if *number == 1 && *header {
                    write(*delimited, line, output, names.iter().map(String::as_str))?;
                }
                let mut fields = vec![""; names.len()];
                for (name, value) in &members {
                    let at = names
                        .iter()
                        .position(|column| column == name)
                        .ok_or_else(|| {
                            E::custom(format!(
                                "item {number} holds '{name}', which no column names"
                            ))
                        })?;
                    fields[at] = value;
                }
                write(*delimited, line, output, fields)
            }
        }
    }
}

impl<'de> DeserializeSeed<'de> for &mut Records<'_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for &mut Records<'_, '_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an array of records")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<(), A::Error> {
        while let Some(row) = items.next_element::<Row>()? {
            self.row::<A::Error>(row)?;
        }
        Ok(())
    }
}

/// One item: a flat object's members in their order, or an array's
/// values.
enum Row {
    Named(Vec<(String, String)>),
    Listed(Vec<String>),
}

impl<'de> de::Deserialize<'de> for Row {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RowVisitor)
    }
}

struct RowVisitor;

impl<'de> Visitor<'de> for RowVisitor {
    type Value = Row;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a flat object or an array of values")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Row, A::Error> {
        let mut members = Vec::new();
        while let Some(name) = map.next_key::<String>()? {
            let value = map.next_value::<Field>()?;
            members.push((name, value.0));
        }
        Ok(Row::Named(members))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut values: A) -> Result<Row, A::Error> {
        let mut fields = Vec::new();
        while let Some(value) = values.next_element::<Field>()? {
            fields.push(value.0);
        }
        Ok(Row::Listed(fields))
    }
}

/// A value one field holds.
struct Field(String);

impl<'de> de::Deserialize<'de> for Field {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FieldVisitor)
    }
}

struct FieldVisitor;

impl Visitor<'_> for FieldVisitor {
    type Value = Field;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("text, a number, a boolean or null, which a field holds")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Field, E> {
        Ok(Field(text.to_string()))
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Field, E> {
        Ok(Field(value.to_string()))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Field, E> {
        Ok(Field(value.to_string()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Field, E> {
        Ok(Field(value.to_string()))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Field, E> {
        Ok(Field(value.to_string()))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Field, E> {
        Ok(Field(String::new()))
    }
}
