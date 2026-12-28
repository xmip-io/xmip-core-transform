# xmip-core-transform

Transformation: one Message's content into a new Message's (the owner,
2026-10-22: *A transformation is not a prepare, just so we are clear*). A
transform unit reads the Stream of the section it transforms a piece at a
time and writes the new content as it goes; the runtime is to keep what it
wrote as the new Stream and make the new Message generation over it, editing
neither (ADR-0013). It may run at receive, at process and at send, while
assignment is done by a Work Process alone; it does not decide acceptance —
that is the Contract's — and does not move bytes.

No node runs a transform unit yet: a Transformation on a Port, Location or
Work Process is
[decided, not built](../../../../doc/architecture/estate-map.md#artifact-steps),
and a node refuses to start a Port or Location that attaches one. The units
below are built and proven by their own tests and `xmip-core-unit`'s.

The standard transform units, each declared once beside its code as a
`xmip-core-node` `unit::Unit`:

| Unit | Does | Settings |
| --- | --- | --- |
| `Convert` | XML (Extensible Markup Language) to and from JSON (JavaScript Object Notation), CSV (comma-separated values) to and from JSON, streamed | `from`, `to`; `arrays`; `root`; `separator`; `header`; `columns` |
| `Stylesheet` | applies an XSLT (Extensible Stylesheet Language Transformations) stylesheet through the engine the step chooses | `engine`; `stylesheet`; `version` |
| `Script` | runs a script, in PowerShell, kept warm | `runtime`; `script` |

**Convert** never holds the content whole. XML is read by the estate's
one XML reader streamed (`codec::xml::streamed`), a piece at a time; JSON
by `serde_json`'s reader through visitors that write as they visit; CSV by
the Foundation's walk of delimited records (`message::record`), a piece at a
time. What it reads and writes goes
through two pieces the step keeps (`xmip-core`'s `kept`), so the output
leaves a piece at a time, not a name or a value at a time. An element is
a member named for it, an attribute a member named `@` and its name, text
beside attributes `#text`. A reader that never looks ahead cannot know an element repeats
until it has written the first, so the elements written as JSON arrays are
named in `arrays`; an element repeating unnamed is refused in words, never
written as two members of one name. What would not be well formed is refused
in words, never written: an attribute given twice, a character XML cannot
carry, such as U+0001, and a CSV header naming one field twice. XML and CSV
meet through JSON, in two steps.

**Stylesheet** chooses its engine (the owner, 2026-10-22: *There are many
XSLT transform engines, versions, let the end user choose*): an engine is a
technology of this capability behind `stylesheet::StylesheetEngine`,
mounted beside `.src`, declaring the XSLT versions it implements, so a
stylesheet needing a version its engine does not implement is refused when
its step is opened. One engine is mounted, `xrust`, at `xrust/`, and nothing
links it: its `url` can look a name up over the network (open
problem 53), so a node has no engine yet. A stylesheet is compiled
when its step is opened, never per Message; what it includes, imports or
reads is answered from beside it and never over a network. XSLT reads a
tree, so a Stylesheet holds the document it transforms.

**Script** runs PowerShell in a process of its own, started when its step
is opened and kept warm: the script is loaded once and handed one Message's
content at a time (the owner, 2026-10-22: *We have to be lenient to people
who do not know all languages*). JavaScript is refused by name, and no
setting allows it (`declaration::script_refusal`, the one rule the
configuration's check and a starting node call). A script is never refused
for being slow; the operations surfaces report its cost and suggest a
compiled unit (`xmip-core-observe`'s `advice`). What the runtime says on its
standard error is read while it runs by one thread of its own
(`script::standard_error`), which keeps the last 64 KiB and counts the bytes
before them, so a runtime may say as much as it likes without blocking.
When it ends, the step's refusal carries those last words, with
`(N earlier bytes dropped)` in front where there were more; a dropped step
ends its runtime and joins that thread. The runtime runs as the root of a
process tree of its own (`script::process_tree`), ended as one: on Windows
in a job object it is placed in before it runs, which kills what is left
in it when it closes; on Unix as the leader of a process group of its own,
killed as a group. So a process the script starts, which inherits the
standard error, never holds it open past the runtime. Where `pwsh` is
absent, the tests that run a script say SKIPPED and fail nothing.

A designer's map and a user's own compiled code are transform units of
their own modules, called the same way (ADR-0066 clause 4).

`doc/architecture/runtime-model.md` sections 3, 10, 20 and 22 govern where and
what it changes, ADR-0042 what a Contract holds and ADR-0066 the units;
`architecture.toml` carries the maturity.
