//! The module's timing program (`doc/governance/rust-style.md` section 5c):
//! a stylesheet compiled once, applied, held to a time. A plain `cargo test`
//! leaves it out; the landing runs it after every other test of the module,
//! alone, one test at a time (`cargo test --test measured --all-features --
//! --test-threads=1`), so what is measured is Xmip's work and not its
//! neighbors'.

use transform::stylesheet::StylesheetEngine;
use xmip_core_transform_xslt::Xslt;

const MAP: &str = "<xsl:stylesheet version='3.0' \
xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
<xsl:template match='/'><Invoice><xsl:apply-templates select='Order/Line'/></Invoice>\
</xsl:template><xsl:template match='Line'><Row><xsl:value-of select='Id'/></Row></xsl:template>\
</xsl:stylesheet>";

#[test]
fn an_order_is_transformed_in_under_a_millisecond() {
    let folder = file::temporary::Folder::new("xslt-measured");
    let map = Xslt
        .compile(MAP, &folder.join("map.xsl"))
        .expect("the stylesheet should compile");
    let order = format!(
        "<Order>{}</Order>",
        "<Line><Id>7</Id><Name>Bolt</Name></Line>".repeat(10)
    );
    let mut written = Vec::new();
    let each = Vec::from_fn(1_000, |_| {
        written.clear();
        let started = std::time::Instant::now();
        map.apply(&mut order.as_bytes(), &mut written)
            .expect("the stylesheet should apply");
        started.elapsed()
    });
    let each = xcore::latency::spread("an order of ten lines transformed", each);
    assert!(
        each.fastest_of_five < std::time::Duration::from_millis(1),
        "{each:?} a message"
    );
}
