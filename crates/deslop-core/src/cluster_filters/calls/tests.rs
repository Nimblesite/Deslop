//! Unit pins for [CLONE-NOISE-LITERAL-VARIATION-CALLS] at the
//! `is_noise_pattern` seam: member count is not a suppression
//! clause, so a two-member family must be judged on its call shapes —
//! convicted when its variation is plain payload, published when the
//! variation is authored interpolation (gh #467) or byte-identical.
//!
//! Every pin is one row of [`PINS`]: two member sources, the needle
//! cutting each member from its source, the harness language, and the
//! verdict the whole noise bank must return. The row's comment is the
//! case; its `why` is the assertion.

use std::{collections::HashMap, path::PathBuf};

use super::super::{NoiseFilter, ParseCache, is_noise_pattern};
use crate::{
    ast::ByteRange,
    fingerprint::Fingerprint,
    state::{FileId, FileRegistry},
};

/// The harness languages the pins name.
const PYTHON: &str = "python";
/// The TypeScript harness language.
const TYPESCRIPT: &str = "typescript";
/// The Dart harness language.
const DART: &str = "dart";
/// The Rust harness language.
const RUST: &str = "rust";

/// The path every member is registered under; one file per member, so
/// the path itself is never evidence.
const MEMBER_PATH: &str = "src.py";
/// Node count of a whole-member fingerprint; above any floor the filter
/// reads.
const MEMBER_NODES: usize = 12;

// Plain payload: an invariant call over a varying plain string, and the
// second member with the same callee and arity.
const PLAIN_A: &str = "def member_a():\n    greet(\"alice\")\n";
const PLAIN_B: &str = "def member_b():\n    greet(\"bob\")\n";

// Authored interpolation: the variation is code choosing data (gh #467).
const INTERP_A: &str = "def member_a():\n    describe(f\"user-{index}\")\n";
const INTERP_B: &str = "def member_b():\n    describe(f\"order-{index}\")\n";

// Byte-identical literals: a copy, never scaffolding.
const SAME_A: &str = "def member_a():\n    greet(\"alice\")\n";
const SAME_B: &str = "def member_a():\n    greet(\"alice\")\n";

/// gh #284 whole-scenario members: an invariant adapter whose bound
/// result flows into the varying assertion through its receiver.
const RECEIVER_FLOW_A: &str = "test(\"points an optional empty record at the null offset\", () => {\n  const schema = loadFixture(\"empty-record-optional.td\");\n  const generated = generateRust(schema, { tdbin: true });\n  expect(generated).toContain(\"pub marker: Option<EmptyMarker>\");\n});\n";
/// The receiver-flow counterpart.
const RECEIVER_FLOW_B: &str = "test(\"points a required empty record at the shared singleton\", () => {\n  const schema = loadFixture(\"empty-record-required.td\");\n  const generated = generateRust(schema, { tdbin: true });\n  expect(generated).toContain(\"pub marker: EmptyMarker\");\n});\n";

/// The gh #285 scenario pair through the whole noise bank.
const TS_SCENARIO_A: &str = "test(\"rejects an unsupported field type\", () => {\n  const schema = buildSchema({ kind: \"record\", fields: [{ name: \"at\", type: \"Duration\" }] });\n  const result = encodeTdbin(schema);\n  expectErrorMessages(result, [\"field type is not supported by the binary codec\"]);\n});\n";
/// The counterpart scenario.
const TS_SCENARIO_B: &str = "test(\"rejects a typed map key\", () => {\n  const schema = buildSchema({ kind: \"record\", fields: [{ name: \"index\", type: \"Map<Point, i32>\" }] });\n  const result = encodeTdbin(schema);\n  expectErrorMessages(result, [\"typed map keys must be scalars\"]);\n});\n";

/// A Rust registry-and-registration run: the invariant constructor binds
/// `registry`, and each varying registration consumes it as a plain method
/// receiver rather than as an argument.
const RUST_REGISTRY_A: &str = "fn stored_files() {\n    let mut registry = FileRegistry::new();\n    let stored_file_id = registry.register(PathBuf::from(\"stored.rs\"));\n    let requested_file_id = registry.register(PathBuf::from(\"requested.rs\"));\n}\n";
/// The registry counterpart: same shape, different path payloads.
const RUST_REGISTRY_B: &str = "fn compared_files() {\n    let mut registry = FileRegistry::new();\n    let left = registry.register(PathBuf::from(\"left.py\"));\n    let right = registry.register(PathBuf::from(\"right.py\"));\n}\n";

/// Two calls whose payload is wrapped by *different* constructors. The
/// authored string agrees; what differs is which helper builds the value.
const WRAPPER_CALLEE_A: &str = "buildRequest(Url.parse(\"endpoint\"))";
/// The counterpart, reaching for a different constructor.
const WRAPPER_CALLEE_B: &str = "buildRequest(Uri.resolve(\"endpoint\"))";

/// Two TypeScript test cases with byte-identical multi-statement bodies
/// and differing names: the bodies are the duplicate, the names are not
/// payload.
const TS_TEST_A: &str = "it('renders the header', () => {\n  const view = mount(Header);\n  expect(view.text()).toContain('Deslop');\n  expect(view.find('nav').length).toBe(1);\n});\n";
/// The counterpart, differing only in the test name.
const TS_TEST_B: &str = "it('renders the footer', () => {\n  const view = mount(Header);\n  expect(view.text()).toContain('Deslop');\n  expect(view.find('nav').length).toBe(1);\n});\n";

/// Two Dart `group` wrappers, each holding one identical test body, whose
/// only difference is the group name.
const DART_GROUP_A: &str = "group('upload', () {\n  test('supports progress', () {\n    final bloc = CounterBloc();\n    expect(bloc.state, equals(0));\n  });\n});\n";
/// The counterpart, differing only in the group name.
const DART_GROUP_B: &str = "group('download', () {\n  test('supports progress', () {\n    final bloc = CounterBloc();\n    expect(bloc.state, equals(0));\n  });\n});\n";

/// One browser check inside a test body: the member is the awaited
/// `locator().boundingBox()` expression, not the test case around it.
const AWAITED_LOCATOR_A: &str = "test(\"the header sits above the sidebar\", async ({ page }) => {\n  const headerBox = await page.locator(\".site-header\").boundingBox();\n  expect(headerBox.y).toBe(0);\n});\n";
/// A second check on another selector, awaited the same way.
const AWAITED_LOCATOR_B: &str = "test(\"the stamp sits above the filters\", async ({ page }) => {\n  const stampBox = await page.locator(\".atlas-publication\").boundingBox();\n  expect(stampBox.y).toBe(0);\n});\n";

/// The same awaited check inside a plain helper, with no call around it
/// at all.
const AWAITED_IN_HELPER_A: &str = "export async function checkHeader(page) {\n  const headerBox = await page.locator(\".site-header\").boundingBox();\n  expect(headerBox.y).toBe(0);\n}\n";
/// A second helper on another selector, awaited the same way.
const AWAITED_IN_HELPER_B: &str = "export async function checkStamp(page) {\n  const stampBox = await page.locator(\".atlas-publication\").boundingBox();\n  expect(stampBox.y).toBe(0);\n}\n";

/// A typed decorator's overload block: a type variable bound by one call,
/// then overload signatures that carry no call at all.
const OVERLOADS_COMMAND: &str = "CmdType = t.TypeVar(\"CmdType\", bound=Command)\n\n@t.overload\ndef command(name: _AnyCallable) -> Command: ...\n\n@t.overload\ndef command(name: str | None, cls: type[CmdType], **attrs: t.Any) -> t.Callable[[_AnyCallable], CmdType]: ...\n";
/// The same block for the group decorator — the systematic rename
/// `command -> group`, `CmdType -> GrpType`, and nothing else.
const OVERLOADS_GROUP: &str = "GrpType = t.TypeVar(\"GrpType\", bound=Group)\n\n@t.overload\ndef group(name: _AnyCallable) -> Group: ...\n\n@t.overload\ndef group(name: str | None, cls: type[GrpType], **attrs: t.Any) -> t.Callable[[_AnyCallable], GrpType]: ...\n";

/// The gh #284 shape across two producers: a Rust scenario and a
/// TypeScript scenario share the produce-then-assert idiom, and the only
/// literal-free position — the producer whose result the varying
/// assertions consume — names a different helper in each.
const PRODUCER_RUST: &str = "test(\"documents the generated Rust module\", () => {\n  const schema = loadFixture(\"documented-records.td\");\n  const generated = generateRust(schema, { tdbin: true });\n  expect(generated).toContain(\"pub struct Customer {\");\n});\n";
/// The TypeScript counterpart, produced by a different helper.
const PRODUCER_TYPESCRIPT: &str = "test(\"generates the Option scalar layout\", () => {\n  const schema = loadFixture(\"option-scalars.td\");\n  const generated = generateTypeScript(schema, { tdbin: true });\n  expect(generated).toContain(\"export type OptionScalars = {\");\n});\n";

/// How both members of a pin are cut from their sources.
#[derive(Clone, Copy)]
enum Cut {
    /// From the file start through the end of the call statement
    /// holding `needle` — a whole member.
    Statement,
    /// Exactly the call from `needle` through the source's last closing
    /// parenthesis, so the filter judges the call itself.
    Call,
    /// The expression from `needle` through the end of `close` — a
    /// member that is neither a whole statement nor a whole call.
    Expression(&'static str),
}

/// One pin: two members cut from their sources around `needle`, the
/// harness language, and the verdict the whole noise bank must return.
struct Pin {
    /// How both members are cut.
    cut: Cut,
    /// The members' sources.
    sources: [&'static str; 2],
    /// What locates each member inside its source.
    needle: &'static str,
    /// The harness language both members are parsed as.
    language: &'static str,
    /// The verdict the noise bank must return.
    expected: Option<NoiseFilter>,
    /// Why — the assertion message.
    why: &'static str,
}

impl Pin {
    /// Builds a pin.
    const fn new(
        cut: Cut,
        sources: [&'static str; 2],
        needle: &'static str,
        language: &'static str,
        expected: Option<NoiseFilter>,
        why: &'static str,
    ) -> Self {
        Self {
            cut,
            sources,
            needle,
            language,
            expected,
            why,
        }
    }

    /// A whole-statement pair the noise bank must convict as
    /// literal-variation scaffolding.
    const fn convicted_statement(
        sources: [&'static str; 2],
        needle: &'static str,
        language: &'static str,
        why: &'static str,
    ) -> Self {
        Self::new(
            Cut::Statement,
            sources,
            needle,
            language,
            Some(NoiseFilter::LiteralCalls),
            why,
        )
    }

    /// A whole-statement pair the noise bank must let publish.
    const fn published_statement(
        sources: [&'static str; 2],
        needle: &'static str,
        language: &'static str,
        why: &'static str,
    ) -> Self {
        Self::new(Cut::Statement, sources, needle, language, None, why)
    }

    /// A bare-call pair the noise bank must let publish.
    const fn published_call(
        sources: [&'static str; 2],
        needle: &'static str,
        language: &'static str,
        why: &'static str,
    ) -> Self {
        Self::new(Cut::Call, sources, needle, language, None, why)
    }

    /// An expression-cut pair the noise bank must convict.
    const fn convicted_expression(
        cut: Cut,
        sources: [&'static str; 2],
        needle: &'static str,
        language: &'static str,
        why: &'static str,
    ) -> Self {
        Self::new(
            cut,
            sources,
            needle,
            language,
            Some(NoiseFilter::LiteralCalls),
            why,
        )
    }
}

/// A plain-literal two-member pair at the Split stage is exactly the
/// scaffolding shape the filter names: same callee and arity, every
/// literal-bearing position differing, so the family must be convicted.
///
/// An interpolation-varying pair is a copy-pasted pair, not a family to
/// parameterise — the filter must decline and let it publish (gh #467).
///
/// Byte-identical members never match the variation rule: a copy keeps
/// the family's verbatim escape hatch.
///
/// The same gh #285 pair through the whole noise bank: the Split-stage
/// veto must not refuse a two-member family whose call shapes name the
/// scaffolding, and the Render stage must convict it.
///
/// The gh #284 pair whose invariant adapter is consumed through the
/// *receiver* of the varying call: `generateRust` binds `generated`, and
/// `expect(generated).toContain("…")` reads it as the subject of the
/// assertion rather than as an argument. The spec's adapter clause says a
/// bound result that flows into a later varying call is connective
/// plumbing, and a receiver is one way a value flows in, so the
/// whole-scenario pair must be convicted.
///
/// The Rust counterpart of the receiver-flow pin. `FileRegistry::new()`
/// is invariant, carries no literal, and binds `registry` through a
/// `let` — a declaration shape Rust spells `let_declaration` rather than
/// with the `variable_declarator` the other grammars use. Each varying
/// `registry.register(PathBuf::from("…"))` then consumes that binding as
/// a bare method receiver, with no invocation of its own in the callee.
/// Miss either fact and the run reads as an unexplained invariant call,
/// so a registry setup that only varies its path payloads publishes as
/// duplicate implementation.
///
/// A wrapped literal is payload, but the wrapper's callee is not. Two
/// members that hand the same string to *different* constructors differ
/// in which code runs, so the pair is a real difference to report, never
/// one family varying its test data. Reading the whole wrapper node as
/// the payload bytes would make `Url.parse` against `Uri.resolve` look
/// like a differing literal and suppress the pair — a false negative on
/// the single-enclosing-call route, where no nested position exists for
/// [`super::same_call_headers`] to catch the callee on.
///
/// A run of statements that happens to contain exactly one call is not
/// an expression around that call: the `click` overload blocks are one
/// code renamed throughout, and judging them by the one `TypeVar` call
/// they contain — whose string is the type variable's own name — hid the
/// copy. A member holding a complete statement keeps the sequence rule,
/// which refuses to convict a run of call-free definitions
/// ([CLONE-NOISE-LITERAL-VARIATION-CALLS-MEMBER-CALL],
/// [CLONE-NOISE-LITERAL-VARIATION-CALLS-COVERED-STATEMENT]).
///
/// A literal-free adapter may name a different helper in each member:
/// the scaffold is the produce-then-assert idiom, not the producer.
const STATEMENT_PINS: &[Pin] = &[
    Pin::convicted_statement(
        [PLAIN_A, PLAIN_B],
        "greet(",
        PYTHON,
        "a two-member family varying one plain string literal over a \
        shared callee is [CLONE-NOISE-LITERAL-VARIATION-CALLS] \
        scaffolding and must be convicted at the Split stage",
    ),
    Pin::published_statement(
        [INTERP_A, INTERP_B],
        "describe(",
        PYTHON,
        "the differing argument is authored interpolation — code choosing \
        data — so the pair is a copy-paste pair and must publish",
    ),
    Pin::published_statement(
        [SAME_A, SAME_B],
        "greet(",
        PYTHON,
        "members whose literals all agree are a byte-identical copy and \
        must not be convicted by the literal-variation filter",
    ),
    Pin::convicted_statement(
        [TS_SCENARIO_A, TS_SCENARIO_B],
        "encodeTdbin",
        TYPESCRIPT,
        "the two-member scenario family must be convicted through the \
        full noise bank",
    ),
    Pin::convicted_statement(
        [RECEIVER_FLOW_A, RECEIVER_FLOW_B],
        "generateRust(",
        TYPESCRIPT,
        "the invariant `generateRust` adapter binds `generated`, which the \
        varying `expect(generated).toContain(…)` consumes as its receiver; \
        a value flowing into the callee is still flowing into the call, so \
        the scenario pair is literal-variation scaffolding",
    ),
    Pin::convicted_statement(
        [RUST_REGISTRY_A, RUST_REGISTRY_B],
        "registry.register(",
        RUST,
        "the invariant `FileRegistry::new()` binds `registry` through a Rust \
        `let`, and every varying registration consumes that binding as its \
        method receiver; the run is call scaffolding, not a clone",
    ),
    Pin::published_statement(
        [WRAPPER_CALLEE_A, WRAPPER_CALLEE_B],
        "buildRequest(",
        TYPESCRIPT,
        "the two members hand the same string to different constructors; \
        the difference is which code runs, not the data it is given, so \
        the pair must publish",
    ),
    Pin::published_statement(
        [OVERLOADS_COMMAND, OVERLOADS_GROUP],
        "t.TypeVar(",
        PYTHON,
        "the members are runs of overload definitions renamed throughout, not \
        one call varying its literal",
    ),
    Pin::convicted_statement(
        [PRODUCER_RUST, PRODUCER_TYPESCRIPT],
        "loadFixture(",
        TYPESCRIPT,
        "the producer position carries no literal and its result flows into \
        the varying assertion, so a different producer name is plumbing, \
        not logic",
    ),
];

/// A call carrying a statement-bearing argument is judged by that body,
/// never by the string literal beside it: two test cases whose bodies
/// are copies are a clone, whatever their names say
/// ([CLONE-NOISE-LITERAL-VARIATION-CALLS]).
///
/// The same rule one level up: a `group` wrapper carries a body, so its
/// name is not payload and the wrapper pair must publish.
const CALL_PINS: &[Pin] = &[
    Pin::published_call(
        [TS_TEST_A, TS_TEST_B],
        "it(",
        TYPESCRIPT,
        "the members' bodies are byte-identical statements, so the differing \
        test name is not literal-variation payload",
    ),
    Pin::published_call(
        [DART_GROUP_A, DART_GROUP_B],
        "group(",
        DART,
        "a wrapper whose argument carries statements is authored logic, \
        never scaffolding varying a literal",
    ),
];

/// A member that is the `await` of one call and has no enclosing call
/// at all — the check sits in a plain function body — is judged by the
/// one call it holds exactly as one inside a test body is
/// ([CLONE-NOISE-LITERAL-VARIATION-CALLS-MEMBER-CALL]). Inside a test
/// body, the smallest call enclosing the member carries that body and
/// may not judge it; the member is judged by the one call it holds,
/// whose selector varies.
const EXPRESSION_PINS: &[Pin] = &[
    Pin::convicted_expression(
        Cut::Expression(".boundingBox()"),
        [AWAITED_IN_HELPER_A, AWAITED_IN_HELPER_B],
        "await page",
        TYPESCRIPT,
        "no call encloses the awaited expression, so nothing but the call it \
        holds can judge it, and that call varies only its selector",
    ),
    Pin::convicted_expression(
        Cut::Expression(".boundingBox()"),
        [AWAITED_LOCATOR_A, AWAITED_LOCATOR_B],
        "await page",
        TYPESCRIPT,
        "the awaited call is `page.locator(SELECTOR).boundingBox()` in both \
        members and only the selector differs; the test case around it is \
        not the member",
    ),
];

// Every pin, through the whole noise bank, returns its verdict.
#[test]
fn every_pin_gets_its_verdict_through_the_noise_bank() {
    let pins = STATEMENT_PINS
        .iter()
        .chain(CALL_PINS)
        .chain(EXPRESSION_PINS);
    for pin in pins {
        let found = pin.verdict();
        assert_eq!(
            found,
            pin.expected,
            "{why} (language {}, needle {:?})",
            pin.language,
            pin.needle,
            why = pin.why
        );
    }
}

/// The member corpus: registered sources plus one whole-member
/// fingerprint apiece, mirroring the whole-filter harness the
/// polymorphic and dict-assert pins use.
struct Corpus {
    registry: FileRegistry,
    sources: Vec<(FileId, &'static str)>,
    members: Vec<Fingerprint>,
    language: &'static str,
}

impl Corpus {
    fn new(language: &'static str) -> Self {
        Self {
            registry: FileRegistry::new(),
            sources: Vec::new(),
            members: Vec::new(),
            language,
        }
    }

    /// Registers `source` and offers `byte_range` of it as one member.
    fn member(mut self, source: &'static str, byte_range: ByteRange) -> Self {
        let file_id = self.registry.register(PathBuf::from(MEMBER_PATH));
        self.sources.push((file_id, source));
        self.members.push(Fingerprint {
            hash: [0_u8; 32],
            file_id,
            byte_range,
            node_count: MEMBER_NODES,
        });
        self
    }

    /// Runs the whole noise bank over the members.
    fn verdict(self) -> Option<NoiseFilter> {
        let sources: HashMap<FileId, Vec<u8>> = self
            .sources
            .iter()
            .map(|(file_id, text)| (*file_id, text.as_bytes().to_vec()))
            .collect();
        let languages: HashMap<FileId, &'static str> = self
            .sources
            .iter()
            .map(|(file_id, _)| (*file_id, self.language))
            .collect();
        is_noise_pattern(&self.members, &sources, &languages, &ParseCache::new())
    }
}

impl Pin {
    /// The byte range `source` contributes as a member under `cut`.
    fn member_range(&self, source: &'static str) -> ByteRange {
        assert!(
            source.contains(self.needle),
            "fixture needle {:?} must exist in the member source",
            self.needle
        );
        let start = source.find(self.needle).unwrap_or_default();
        match self.cut {
            // The file start through the end of the statement holding
            // the needle.
            Cut::Statement => ByteRange {
                start: 0,
                end: source.len().saturating_sub(1).max(start),
            },
            // The needle through the source's last closing parenthesis.
            Cut::Call => {
                assert!(
                    source.contains(')'),
                    "a closing parenthesis must exist in the member source"
                );
                let end = source
                    .rfind(')')
                    .map_or(source.len(), |close| close.saturating_add(1));
                ByteRange { start, end }
            }
            // The needle through the end of `close`.
            Cut::Expression(close) => {
                assert!(
                    source.contains(close),
                    "fixture close {close:?} must exist in the member source"
                );
                let end = source
                    .find(close)
                    .map_or(source.len(), |at| at.saturating_add(close.len()));
                ByteRange { start, end }
            }
        }
    }

    /// Builds both members and runs the whole noise bank over them.
    fn verdict(&self) -> Option<NoiseFilter> {
        Corpus::new(self.language)
            .member(self.sources[0], self.member_range(self.sources[0]))
            .member(self.sources[1], self.member_range(self.sources[1]))
            .verdict()
    }
}
