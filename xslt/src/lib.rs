#![forbid(unsafe_code)]
// It hands the document a Party sent to the engine, and reads nothing of it
// by index or by sum itself; held to that (rust-design rule 13).
#![warn(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

//! Xmip's own XSLT engine — a technology of `xmip-core-transform`, beside
//! `xrust`: a step chooses by its `engine` (the owner, 2026-10-22: *There are
//! many XSLT transform engines, versions, let the end user choose*).
//!
//! It implements XSLT 3.0, `xsl:mode`, maps, JSON and packages among it, and
//! runs stylesheets of 2.0 and of 1.0 as 3.0 has them run. A stylesheet is
//! compiled once, when its step is opened, and every thread applies that one.
//!
//! What `xsl:output` asks for is what is written: XML, HTML, XHTML, text,
//! JSON or adaptive, in the encoding it names. A step writes one Stream, so a
//! stylesheet that writes another document by `xsl:result-document` is
//! refused at the Message rather than half kept.
//!
//! Offline (ADR-0045, amendment 2026-10-22): the engine reads files in the
//! stylesheet's own folder and below, for `xsl:include`, `xsl:import`,
//! `document()`, `unparsed-text()` and the rest alike, and no other address.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

use codec::xml::model;
use codec::xml::tree::Refused;
use stream::BaseStream;
use transform::TransformError;
use transform::stylesheet::{CompiledStylesheet, StylesheetEngine};
use xml_engine::xslt::{Stylesheet, Transformation};
use xml_engine::{Document, EvaluationLimits, Resources};

/// The engine, as a step's `engine` names it: `xmip`.
#[derive(Debug)]
pub struct Xslt;

impl StylesheetEngine for Xslt {
    fn name(&self) -> &'static str {
        "xmip"
    }

    fn versions(&self) -> &'static [&'static str] {
        &["1.0", "2.0", "3.0"]
    }

    fn compile(
        &self,
        stylesheet: &str,
        place: &Path,
    ) -> Result<Box<dyn CompiledStylesheet>, TransformError> {
        let place = std::path::absolute(place).map_err(folder)?;
        let mut beside = Resources::new();
        beside
            .allow_files_below(place.parent().unwrap_or(&place))
            .map_err(folder)?;
        let beside = Arc::new(beside);
        let read = model::own(stylesheet, Some(&place)).map_err(said)?;
        let compiled = Stylesheet::builder()
            .resources(Arc::clone(&beside))
            .compile(&read.root())
            .map_err(said)?;
        Ok(Box::new(Compiled { compiled, beside }))
    }
}

/// A stylesheet, compiled once for every thread.
struct Compiled {
    compiled: Stylesheet,
    /// What it may read beside itself as it is applied.
    beside: Arc<Resources>,
}

impl CompiledStylesheet for Compiled {
    fn apply(&self, input: &mut dyn Read, output: &mut dyn Write) -> Result<(), TransformError> {
        let mut source = String::new();
        input.read_to_string(&mut source).map_err(|failed| {
            TransformError::new(format!("the document is not UTF-8 text: {failed}"))
        })?;
        let read = model::sent(&source).map_err(|refused| not_a_document(&refused))?;
        self.applied(&read, &source, output)
    }

    fn apply_to(&self, content: &BaseStream, output: &mut dyn Write) -> Result<(), TransformError> {
        let text = content
            .text()
            .map_err(|refused| TransformError::new(format!("the document: {refused}")))?;
        let read = content
            .form(|_| model::sent(text))
            .map_err(|refused| not_a_document(&refused))?;
        self.applied(&read, text, output)
    }
}

impl Compiled {
    /// The stylesheet over `read`, parsed of `source`, written to `output`.
    fn applied(
        &self,
        read: &Document,
        source: &str,
        output: &mut dyn Write,
    ) -> Result<(), TransformError> {
        let results = Transformation::new(&self.compiled)
            .resources(Arc::clone(&self.beside))
            .limits(EvaluationLimits::default().max_steps(model::steps(source, 10_000)))
            .text_results(true)
            .max_stack_bytes(STACK)
            .source(read.root())
            .run()
            .into_result()
            .map_err(said)?;
        if let Some(other) = results.secondary().first() {
            return Err(TransformError::new(format!(
                "it writes {} by xsl:result-document, and a step writes one Stream",
                other.uri().unwrap_or("another document")
            )));
        }
        let written = results.principal().to_bytes().map_err(said)?;
        output
            .write_all(&written)
            .and_then(|()| output.flush())
            .map_err(|failed| {
                TransformError::new(format!("the result could not be written: {failed}"))
            })
    }
}

/// The stack a stylesheet is applied on, a thread's own: templates call each
/// other some twelve thousand deep in it, and one that goes deeper is refused.
/// The engine's own 256 MiB doubled what a small document costs (measured
/// 2026-12-29).
const STACK: usize = 32 << 20;

fn not_a_document(refused: &Refused) -> TransformError {
    TransformError::new(format!("the document: {refused}"))
}

/// What the engine refused, in its own words.
fn said(failed: impl std::fmt::Display) -> TransformError {
    TransformError::new(failed.to_string())
}

fn folder(failed: impl std::fmt::Display) -> TransformError {
    TransformError::new(format!("the stylesheet's folder cannot be read: {failed}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use file::temporary::Folder;

    /// The stylesheet of `version` whose content is `body`.
    fn sheet(version: &str, body: &str) -> String {
        format!(
            "<xsl:stylesheet version='{version}' \
             xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>{body}</xsl:stylesheet>"
        )
    }

    fn applied(
        compiled: &dyn CompiledStylesheet,
        document: &str,
    ) -> Result<String, TransformError> {
        let mut written = Vec::new();
        compiled.apply(&mut document.as_bytes(), &mut written)?;
        Ok(String::from_utf8_lossy_owned(written))
    }

    fn compiled(
        folder: &Folder,
        text: &str,
    ) -> Result<Box<dyn CompiledStylesheet>, TransformError> {
        Xslt.compile(text, &folder.join("map.xsl"))
    }

    const BARE: &str = "<xsl:output omit-xml-declaration='yes'/>";

    #[test]
    fn a_stylesheet_of_each_version_transforms_on_any_thread() {
        let folder = Folder::new("xslt-apply");
        for version in Xslt.versions() {
            let map = sheet(
                version,
                &format!(
                    "{BARE}<xsl:template match='/'><Invoice><xsl:apply-templates select='Order/Id'/>\
                     </Invoice></xsl:template><xsl:template match='Id'><Number>\
                     <xsl:value-of select='.'/></Number></xsl:template>"
                ),
            );
            let map = compiled(&folder, &map).expect("the stylesheet should compile");
            assert_eq!(
                applied(&*map, "<Order><Id>A&amp;1</Id></Order>").expect("it should apply"),
                "<Invoice><Number>A&amp;1</Number></Invoice>"
            );
            let elsewhere =
                std::thread::spawn(move || applied(&*map, "<Order><Id>B-2</Id></Order>"))
                    .join()
                    .expect("the other thread should not panic");
            assert_eq!(
                elsewhere.expect("it should apply on another thread"),
                "<Invoice><Number>B-2</Number></Invoice>"
            );
        }
    }

    #[test]
    fn what_3_0_brought_is_there_and_json_is_written() {
        let folder = Folder::new("xslt-json");
        let map = sheet(
            "3.0",
            "<xsl:output method='json'/><xsl:template match='/'>\
             <xsl:map><xsl:for-each-group select='Order/Line' group-by='@kind'>\
             <xsl:map-entry key='string(current-grouping-key())' \
             select='sum(current-group()/@amount)'/></xsl:for-each-group></xsl:map></xsl:template>",
        );
        let map = compiled(&folder, &map).expect("the stylesheet should compile");
        let order = "<Order><Line kind='a' amount='1'/><Line kind='b' amount='5'/>\
                     <Line kind='a' amount='2'/></Order>";
        assert_eq!(
            applied(&*map, order).expect("it should apply"),
            r#"{"a":3,"b":5}"#
        );
    }

    #[test]
    fn what_the_output_names_is_what_is_written() {
        let folder = Folder::new("xslt-output");
        let written = |output: &str| {
            let map = sheet(
                "1.0",
                &format!(
                    "{output}<xsl:template match='/'><p><xsl:value-of select='a'/><br/></p>\
                     </xsl:template>"
                ),
            );
            let map = compiled(&folder, &map).expect("the stylesheet should compile");
            let mut out = Vec::new();
            map.apply(&mut "<a>1 &lt; Å</a>".as_bytes(), &mut out)
                .expect("it should apply");
            out
        };
        assert_eq!(written("<xsl:output method='text'/>"), "1 < Å".as_bytes());
        assert_eq!(
            written("<xsl:output method='html' indent='no'/>"),
            "<p>1 &lt; Å<br></p>".as_bytes()
        );
        let latin = written("<xsl:output encoding='ISO-8859-1'/>");
        assert!(latin.ends_with(b"<p>1 &lt; \xC5<br/></p>"), "{latin:?}");
        assert!(
            written("").starts_with(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>"),
            "XML says what it is"
        );
    }

    #[test]
    fn a_stylesheet_reads_beside_itself_and_nothing_else() {
        let folder = Folder::new("xslt-beside");
        let outside = Folder::new("xslt-outside");
        let common = sheet("1.0", "<xsl:template match='b'>B</xsl:template>");
        std::fs::write(folder.join("common.xsl"), &common).expect("written");
        std::fs::write(outside.join("common.xsl"), &common).expect("written");
        let wide = format!(
            "\u{feff}<?xml version='1.0' encoding='UTF-16'?>{}",
            sheet("1.0", "<xsl:template match='c'>\u{c5}</xsl:template>")
        );
        std::fs::write(folder.join("wide.xsl"), codec::utf16::encode(&wide)).expect("written");
        std::fs::write(folder.join("codes.xml"), "<c>SE</c>").expect("written");
        std::fs::write(outside.join("codes.xml"), "<c>SE</c>").expect("written");
        let elsewhere = |file: &str| {
            let place = outside.join(file);
            xml_engine::uri::file_path_to_uri(place.to_str().expect("the folder should be UTF-8"))
        };
        let including = |place: &str| {
            compiled(
                &folder,
                &sheet("1.0", &format!("<xsl:include href='{place}'/>")),
            )
        };
        assert!(including("common.xsl").is_ok());
        let wide = including("wide.xsl").expect("an include in UTF-16 should be read");
        let written = applied(&*wide, "<c/>").expect("it should apply");
        assert!(written.ends_with('\u{c5}'), "{written}");
        for place in [&elsewhere("common.xsl"), "https://example.test/common.xsl"] {
            assert!(including(place).is_err(), "{place}");
        }
        let reading = |place: &str| {
            let map = sheet(
                "1.0",
                &format!(
                    "{BARE}<xsl:template match='/'><r><xsl:value-of select=\"document('{place}')\"/>\
                     </r></xsl:template>"
                ),
            );
            applied(&*compiled(&folder, &map)?, "<a/>")
        };
        assert_eq!(reading("codes.xml").expect("it lies beside"), "<r>SE</r>");
        for place in [&elsewhere("codes.xml"), "http://example.test/codes.xml"] {
            assert!(reading(place).is_err(), "{place}");
        }
    }

    #[test]
    fn a_document_the_estate_refuses_and_a_second_result_are_refused() {
        let folder = Folder::new("xslt-refused");
        let map = sheet("2.0", "<xsl:template match='/'><r/></xsl:template>");
        let map = compiled(&folder, &map).expect("the stylesheet should compile");
        let levels = codec::depth::MAX_DEPTH.saturating_add(1);
        for document in [
            "<Order>".to_string(),
            "<!DOCTYPE a [<!ENTITY e 'x'>]><a>&e;</a>".to_string(),
            format!("{}{}", "<n>".repeat(levels), "</n>".repeat(levels)),
        ] {
            let refused = applied(&*map, &document).expect_err("it should be refused");
            assert!(refused.message.starts_with("the document: "), "{refused}");
        }
        let two = sheet(
            "2.0",
            "<xsl:template match='/'><r/><xsl:result-document href='other.xml'><o/>\
             </xsl:result-document></xsl:template>",
        );
        let two = compiled(&folder, &two).expect("the stylesheet should compile");
        let refused = applied(&*two, "<a/>").expect_err("a step writes one Stream");
        assert!(refused.message.contains("one Stream"), "{refused}");
        assert!(!folder.join("other.xml").exists());
    }

    #[test]
    fn a_template_that_calls_itself_without_end_is_refused() {
        let folder = Folder::new("xslt-endless");
        let map = sheet(
            "1.0",
            "<xsl:template match='/' name='again'><a><xsl:call-template name='again'/></a>\
             </xsl:template>",
        );
        let map = compiled(&folder, &map).expect("the stylesheet should compile");
        assert!(applied(&*map, "<a/>").is_err());
    }
}
