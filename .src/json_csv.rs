//! JSON written as CSV, a record at a time, the reverse of `csv_json`: an
//! array whose items are flat objects, written in the columns a step names
//! or the first object's members in their order, with a header record
//! where the step says so; or an array of arrays, each a record. A member
//! no column names, and a value a field cannot hold — an object or an
//! array — is refused in words, never dropped.
//!
//! The JSON is read through `serde_json`'s reader one item at a time: what
//! is held is one record, its names and values written into one buffer
//! kept between records.

use std::borrow::Cow;
use std::fmt::{self, NumBuffer, Write as _};
use std::io::{BufRead, Write};
use std::ops::Range;

use message::record::Delimited;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::TransformError;
use crate::convert::{keep, kept};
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
        item: Item::default(),
        fields: Vec::new(),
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
    /// The item read, kept between items.
    item: Item,
    /// Where each column's field lies in the item's texts, in the columns'
    /// order, kept between items.
    fields: Vec<Range<usize>>,
}

/// One item as it was read: its members' names, where it is an object, and
/// its values, written one after another into `texts`.
#[derive(Default)]
struct Item {
    texts: String,
    names: Vec<Range<usize>>,
    values: Vec<Range<usize>>,
}

impl Item {
    fn clear(&mut self) {
        self.texts.clear();
        self.names.clear();
        self.values.clear();
    }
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
        self.number = self.number.saturating_add(1);
        let Self {
            delimited,
            header,
            named,
            output,
            line,
            number,
            item,
            fields,
        } = self;
        let output: &mut dyn Write = &mut **output;
        let texts = item.texts.as_str();
        match row {
            Row::Listed => write(
                *delimited,
                line,
                output,
                item.values.iter().map(|value| kept(texts, value)),
            ),
            Row::Named => {
                let names = named.get_or_insert_with(|| {
                    Cow::Owned(
                        item.names
                            .iter()
                            .map(|name| kept(texts, name).to_owned())
                            .collect(),
                    )
                });
                if *number == 1 && *header {
                    write(*delimited, line, output, names.iter().map(String::as_str))?;
                }
                fields.clear();
                fields.resize(names.len(), 0..0);
                for (name, value) in item.names.iter().zip(&item.values) {
                    let name = kept(texts, name);
                    let at = names
                        .iter()
                        .position(|column| column == name)
                        .ok_or_else(|| {
                            E::custom(format!(
                                "item {number} holds '{name}', which no column names"
                            ))
                        })?;
                    // A field for each column, so every column has its own.
                    if let Some(field) = fields.get_mut(at) {
                        field.clone_from(value);
                    }
                }
                write(
                    *delimited,
                    line,
                    output,
                    fields.iter().map(|field| kept(texts, field)),
                )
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
        while let Some(row) = items.next_element_seed(ReadItem(&mut self.item))? {
            self.row::<A::Error>(row)?;
        }
        Ok(())
    }
}

/// What one item was: a flat object, or an array of values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Named,
    Listed,
}

/// One item read into the item kept between items.
struct ReadItem<'i>(&'i mut Item);

impl<'de> DeserializeSeed<'de> for ReadItem<'_> {
    type Value = Row;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Row, D::Error> {
        self.0.clear();
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ReadItem<'_> {
    type Value = Row;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a flat object or an array of values")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Row, A::Error> {
        let Item {
            texts,
            names,
            values,
        } = self.0;
        while let Some(name) = map.next_key_seed(Name(texts))? {
            let value = map.next_value_seed(Field(texts))?;
            names.push(name);
            values.push(value);
        }
        Ok(Row::Named)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut read: A) -> Result<Row, A::Error> {
        let Item { texts, values, .. } = self.0;
        while let Some(value) = read.next_element_seed(Field(texts))? {
            values.push(value);
        }
        Ok(Row::Listed)
    }
}

/// A member's name, written into the item's texts.
struct Name<'t>(&'t mut String);

impl<'de> DeserializeSeed<'de> for Name<'_> {
    type Value = Range<usize>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for Name<'_> {
    type Value = Range<usize>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a member's name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(keep(self.0, name))
    }
}

/// A value one field holds, written into the item's texts as the field's
/// text.
struct Field<'t>(&'t mut String);

impl<'de> DeserializeSeed<'de> for Field<'_> {
    type Value = Range<usize>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl Visitor<'_> for Field<'_> {
    type Value = Range<usize>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("text, a number, a boolean or null, which a field holds")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
        Ok(keep(self.0, text))
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(keep(self.0, if value { "true" } else { "false" }))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(keep(self.0, value.format_into(&mut NumBuffer::new())))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(keep(self.0, value.format_into(&mut NumBuffer::new())))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
        let start = self.0.len();
        write!(self.0, "{value}").map_err(E::custom)?;
        Ok(start..self.0.len())
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(keep(self.0, ""))
    }
}
