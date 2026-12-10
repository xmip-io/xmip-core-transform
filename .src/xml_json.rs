//! XML read as JSON, a piece at a time: an element is a member named for
//! it, its attributes members of its own named `@` and the attribute's
//! name, its text a string where it holds nothing else, or `#text` beside
//! its attributes; an element with neither text nor anything inside it is
//! `""`. Every value is text, as XML's are.
//!
//! A reader that never looks ahead cannot know an element repeats until it
//! has written the first, so the elements written as JSON arrays are named
//! (`arrays`), as a schema would say; an element repeating under one parent
//! that is not named, or a named one interrupted by another, is refused in
//! words, never written as two members of one name. Text between an
//! element's children is refused for the same reason: JSON's object has
//! no place for it.
//!
//! The XML is read by the estate's one XML reader streamed
//! (`codec::xml::streamed`), which holds a piece at a time, checks that
//! every end tag closes the element it ends and that one root stands alone,
//! and never builds a document. The names of the elements open, and of the
//! children each has had, are kept in one buffer between elements.

use std::borrow::Cow;
use std::io::{BufRead, Write};
use std::ops::Range;

use codec::xml::streamed::{Streamed, Unread};
use codec::xml::{Event, Tag};

use crate::TransformError;
use crate::convert::{json_string, keep, kept};
use crate::declaration::CONVERT as NAME;

/// How far an element has said what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// Nothing inside it yet but blank text.
    Undecided,
    /// An object: it has attributes or children.
    Object,
    /// A string: it holds text alone.
    Text,
}

/// One element open on the way down.
struct Open {
    /// Where its name lies in the writer's `names`.
    name: Range<usize>,
    form: Form,
    /// A member is written to it, so the next one follows a comma.
    membered: bool,
    /// Where its children begin in the writer's `children`.
    children_from: usize,
    /// Where its children's names begin in the writer's `names`.
    named_from: usize,
    /// The child named in `arrays` whose array is open: where it is in the
    /// writer's `children`.
    array: Option<usize>,
    /// The `#text` member, or the element's own string, is open.
    in_text: bool,
    /// Text written to this element.
    texted: bool,
}

fn refused(why: impl std::fmt::Display) -> TransformError {
    TransformError::new(format!("{NAME}: {why}"))
}

fn unread(failed: &Unread) -> TransformError {
    match failed {
        Unread::Input(failed) => TransformError::of_io(NAME, failed),
        Unread::Malformed(malformed) => refused(format!(
            "the XML is not well formed near byte {}: {}",
            malformed.at, malformed.reason
        )),
    }
}

/// Write the XML read from `input` to `output` as JSON, writing the
/// elements `arrays` names as arrays.
///
/// # Errors
/// The XML is not well formed, an element repeats unnamed, an element
/// holds text beside its children, or reading or writing failed.
pub(crate) fn convert(
    arrays: &[String],
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<(), TransformError> {
    let mut reader = Streamed::document(input).map_err(|failed| unread(&failed))?;
    let mut writer = Writer {
        output,
        arrays,
        open: Vec::new(),
        rooted: false,
        quoted: Vec::new(),
        names: String::new(),
        children: Vec::new(),
        blank: String::new(),
    };
    while let Some(piece) = reader.read().map_err(|failed| unread(&failed))? {
        match piece.event {
            Event::Start(tag) => {
                writer.start(tag.name(), &attributes(&tag)?)?;
                if tag.empty() {
                    writer.end()?;
                }
            }
            Event::End(_) => writer.end()?,
            Event::Text(text) => writer.text(&codec::xml::line_ends(text))?,
            Event::CData(data) => writer.text(&codec::xml::line_ends(data))?,
            Event::Reference(name) => {
                let character = codec::xml::entity(name).map_err(|why| refused(why.message))?;
                writer.text(character.encode_utf8(&mut [0; 4]))?;
            }
            Event::Comment(_) | Event::Instruction { .. } | Event::Doctype(_) => {}
        }
    }
    if !writer.rooted {
        return Err(refused("the XML holds no element"));
    }
    if let Some(open) = writer.open.last() {
        return Err(refused(format!(
            "the element '{}' is never closed",
            kept(&writer.names, &open.name)
        )));
    }
    writer
        .output
        .flush()
        .map_err(|failed| TransformError::of_io(NAME, &failed))
}

/// A start tag's attributes, each name as written and each value read as
/// XML reads it, borrowed from the tag where it needed no reading.
fn attributes<'a>(tag: &Tag<'a>) -> Result<Vec<(&'a str, Cow<'a, str>)>, TransformError> {
    tag.attributes()
        .map(|written| {
            let written = written.map_err(|failed| refused(format!("an attribute: {failed}")))?;
            let value = codec::xml::attribute_value(written.value)
                .map_err(|failed| refused(format!("an attribute's value: {failed}")))?;
            Ok((written.name, value))
        })
        .collect()
}

/// `text` written to `output` as a JSON string through `buffer`, its quotes
/// written where `quotes` says so.
fn write_string(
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

/// The JSON written so far, and the elements open.
struct Writer<'a> {
    output: &'a mut dyn Write,
    arrays: &'a [String],
    open: Vec<Open>,
    rooted: bool,
    /// A JSON string as it is written, kept between strings.
    quoted: Vec<u8>,
    /// The names of the elements open and of each one's children so far,
    /// an element's children's after its own, gone when it ends.
    names: String,
    /// Where each child's name lies in `names`: the children of each
    /// element open, after the children of the element it is in.
    children: Vec<Range<usize>>,
    /// Blank text held until the element open last says whether it is text.
    blank: String,
}

impl Writer<'_> {
    fn put(&mut self, text: &str) -> Result<(), TransformError> {
        self.output
            .write_all(text.as_bytes())
            .map_err(|failed| TransformError::of_io(NAME, &failed))
    }

    /// `text` as a JSON string, its quotes written where `quotes` says so.
    fn put_string(&mut self, text: &str, quotes: Quotes) -> Result<(), TransformError> {
        write_string(self.output, &mut self.quoted, text, quotes)
    }

    /// The blank text held, as a JSON string, its quotes written where
    /// `quotes` says so; none is held after it.
    fn put_blank(&mut self, quotes: Quotes) -> Result<(), TransformError> {
        let written = write_string(self.output, &mut self.quoted, &self.blank, quotes);
        self.blank.clear();
        written
    }

    /// A member's name, `mark` before it, after a comma where one went
    /// before.
    fn member(&mut self, mark: &str, name: &str) -> Result<(), TransformError> {
        let comma = self
            .open
            .last_mut()
            .is_some_and(|open| std::mem::replace(&mut open.membered, true));
        self.put(if comma { ",\"" } else { "\"" })?;
        self.put(mark)?;
        self.put_string(name, Quotes::Neither)?;
        self.put("\":")
    }

    /// The parent made an object, ready for a child or an attribute.
    fn as_object(&mut self) -> Result<(), TransformError> {
        self.close_text()?;
        let Some(open) = self.open.last_mut() else {
            return Ok(());
        };
        match open.form {
            Form::Object => Ok(()),
            Form::Text => Err(refused(format!(
                "the element '{}' holds text beside its children",
                kept(&self.names, &open.name)
            ))),
            Form::Undecided => {
                open.form = Form::Object;
                self.put("{")
            }
        }
    }

    fn start(
        &mut self,
        name: &str,
        attributes: &[(&str, Cow<'_, str>)],
    ) -> Result<(), TransformError> {
        let named = if self.open.is_empty() {
            if self.rooted {
                return Err(refused(format!("a second root element, '{name}'")));
            }
            self.rooted = true;
            self.put("{")?;
            self.put_string(name, Quotes::Both)?;
            self.put(":")?;
            keep(&mut self.names, name)
        } else {
            self.child(name)?
        };
        self.blank.clear();
        self.open.push(Open {
            name: named,
            form: Form::Undecided,
            membered: false,
            children_from: self.children.len(),
            named_from: self.names.len(),
            array: None,
            in_text: false,
            texted: false,
        });
        if !attributes.is_empty() {
            self.as_object()?;
            for (key, value) in attributes {
                self.member("@", key)?;
                self.put_string(value, Quotes::Both)?;
            }
        }
        Ok(())
    }

    /// A child called `name` begins in the element open last; where its
    /// name is kept.
    fn child(&mut self, name: &str) -> Result<Range<usize>, TransformError> {
        self.as_object()?;
        let repeated = self.arrays.iter().any(|array| array == name);
        let open = self
            .open
            .last_mut()
            .ok_or_else(|| refused("no element is open"))?;
        if let Some(array) = open.array.and_then(|at| self.children.get(at))
            && kept(&self.names, array) == name
        {
            let array = array.clone();
            self.put(",")?;
            return Ok(array);
        }
        let closing = open.array.take().is_some();
        let siblings = self.children.get(open.children_from..).unwrap_or_default();
        if siblings
            .iter()
            .any(|child| kept(&self.names, child) == name)
        {
            let parent = kept(&self.names, &open.name);
            return Err(refused(if repeated {
                format!("'{name}' repeats under '{parent}' after another element")
            } else {
                format!("'{name}' repeats under '{parent}'; name it in `arrays`")
            }));
        }
        let at = self.children.len();
        let named = keep(&mut self.names, name);
        self.children.push(named.clone());
        if repeated {
            open.array = Some(at);
        }
        if closing {
            self.put("]")?;
        }
        self.member("", name)?;
        if repeated {
            self.put("[")?;
        }
        Ok(named)
    }

    fn text(&mut self, text: &str) -> Result<(), TransformError> {
        let Some(open) = self.open.last_mut() else {
            return if text.trim().is_empty() {
                Ok(())
            } else {
                Err(refused("text outside the root element"))
            };
        };
        if open.in_text {
            return self.put_string(text, Quotes::Neither);
        }
        let blank = text.trim().is_empty();
        match open.form {
            Form::Undecided if blank => {
                self.blank.push_str(text);
                Ok(())
            }
            Form::Undecided => {
                open.form = Form::Text;
                open.in_text = true;
                self.put("\"")?;
                self.put_blank(Quotes::Neither)?;
                self.put_string(text, Quotes::Neither)
            }
            Form::Object if blank => Ok(()),
            Form::Object if open.texted => Err(refused(format!(
                "the element '{}' holds text beside its children",
                kept(&self.names, &open.name)
            ))),
            Form::Object => {
                open.texted = true;
                self.member("", "#text")?;
                if let Some(open) = self.open.last_mut() {
                    open.in_text = true;
                }
                self.put("\"")?;
                self.put_string(text, Quotes::Neither)
            }
            Form::Text => self.put_string(text, Quotes::Neither),
        }
    }

    fn close_text(&mut self) -> Result<(), TransformError> {
        match self.open.last_mut() {
            Some(open) if open.in_text => {
                open.in_text = false;
                self.put("\"")
            }
            _ => Ok(()),
        }
    }

    fn end(&mut self) -> Result<(), TransformError> {
        self.close_text()?;
        let open = self
            .open
            .pop()
            .ok_or_else(|| refused("an end tag closes nothing"))?;
        match open.form {
            Form::Undecided => self.put_blank(Quotes::Both)?,
            Form::Object if open.array.is_some() => self.put("]}")?,
            Form::Object => self.put("}")?,
            Form::Text => {}
        }
        // Its children's names go with it; its own stays its parent's.
        self.children.truncate(open.children_from);
        self.names.truncate(open.named_from);
        if self.open.is_empty() {
            self.put("}")
        } else {
            Ok(())
        }
    }
}

/// Whether a JSON string is written with its quotes, or inside a string
/// already open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quotes {
    Both,
    Neither,
}
