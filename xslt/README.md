# xmip-core-transform-xslt

Xmip's own XSLT (Extensible Stylesheet Language Transformations) engine, a
technology of
[xmip-core-transform](https://github.com/xmip-io/xmip-core-transform):
an engine the Stylesheet unit chooses by a step's `engine = "xmip"`. It
implements XSLT 3.0, and runs stylesheets of 2.0 and 1.0. A stylesheet is
compiled when its step is opened, and every thread applies that one.

What a stylesheet's `xsl:output` asks for is what is written: XML (Extensible
Markup Language), HTML, XHTML, text, JSON or adaptive, in the encoding it
names. XML says so in its first line unless `omit-xml-declaration="yes"`, as
the standard has it. A step writes one Stream, so a stylesheet that writes
another document by `xsl:result-document` is refused.

Offline (ADR-0045, amendment 2026-10-22): the engine reads files in the
stylesheet's own folder and below, whatever names them, and no other
address. Applying a stylesheet has as many steps as a document of its length
has a claim to, and is refused past them.

The XML engine under it is linked from the fork the root's `Cargo.toml` names, by its commit
(ADR-0066, amendment 2026-12-29).

## Build and test

```powershell
cargo test --package xmip-core-transform-xslt
```

It builds only inside the estate (ADR-0016, amendment 2026-11-27).
