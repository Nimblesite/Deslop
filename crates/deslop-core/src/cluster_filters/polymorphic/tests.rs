//! Unit tests for the polymorphic-signature filter's widened subject
//! resolution ([CLONE-NOISE-POLYMORPHIC-SIGNATURE]).
//!
//! The spec's widened direction is language-agnostic: when a member
//! view is wider than any single function, the subject is "the sole
//! function the range contains with nothing but declaration scaffolding
//! (imports, docstrings, the class shell) around it". The E2E red
//! (`issue_331_template_stamped_widget_scaffolds_do_not_surface`) pins
//! the user-visible outcome; the tests here pin the seam itself — a
//! whole-class Dart view must resolve its sole `@override` method as
//! the subject, which is what lets the framework-scaffold conviction
//! fire at all.

use std::collections::HashMap;

use super::super::{collect_snippets, is_noise_pattern, NoiseFilter, ParseCache};
use crate::{
    ast::ByteRange,
    fingerprint::Fingerprint,
    state::{FileId, FileRegistry},
};

/// The template-stamped Flutter widget scaffold, parameterised by the
/// one body expression a template stamps per app — the #331 corpus.
fn widget_scaffold(body: &str) -> String {
    scaffold(body, FRAMEWORK_BASE, OVERRIDE_MARKER)
}

/// Known Flutter base class.
const FRAMEWORK_BASE: &str = "StatelessWidget";
/// Ordinary base class without a known framework contract.
const GENERIC_BASE: &str = "DomainBase";
/// Explicit override proof.
const OVERRIDE_MARKER: &str = "@override";
/// Class member without an override marker.
const NO_MARKER: &str = "";
/// Language of every fixture in this module.
const DART: &str = "dart";

/// The same scaffold with the `@override` annotation removed — an
/// ordinary same-named class, no compiler proof of any contract.
fn widget_scaffold_without_marker(body: &str) -> String {
    scaffold(body, FRAMEWORK_BASE, NO_MARKER)
}

/// Builds one class with the requested contract and body.
fn scaffold(body: &str, base: &str, marker: &str) -> String {
    format!(
        "class ExampleApp extends {base} {{\n\
         \x20 const ExampleApp({{super.key}});\n\
         \x20 {marker}\n\
         \x20 Widget build(BuildContext context) {{\n\
         \x20   return MaterialApp(home: {body});\n\
         \x20 }}\n\
         }}\n"
    )
}

/// The four bodies the #331 fixture stamps into the scaffold. Each
/// diverges in normalised shape, so the bodies-differ requirement holds.
const STAMPED_BODIES: [&str; 4] = [
    "Text(\"alpha\")",
    "Column(children: [Text(\"beta\")])",
    "Container(width: 4, color: Colors.red)",
    "ListView(shrinkWrap: true)",
];

/// One whole-file fingerprint per source, in registration order — the
/// member shape a module-wide fused view produces.
struct Component {
    members: Vec<Fingerprint>,
    sources: HashMap<FileId, Vec<u8>>,
    languages: HashMap<FileId, &'static str>,
}

impl Component {
    /// Registers one Dart file per `bodies` entry, fingerprinted over
    /// its whole extent.
    fn across_files(bodies: &[String]) -> Self {
        let mut registry = FileRegistry::new();
        let mut component = Self {
            members: Vec::new(),
            sources: HashMap::new(),
            languages: HashMap::new(),
        };
        for body in bodies {
            let file_id =
                registry.register(format!("example_{}.dart", component.members.len()).into());
            let source = body.clone().into_bytes();
            let end = source.len();
            let _previous = component.sources.insert(file_id, source);
            let _language = component.languages.insert(file_id, DART);
            component.members.push(Fingerprint {
                hash: [0_u8; 32],
                file_id,
                byte_range: ByteRange { start: 0, end },
                node_count: 20,
            });
        }
        component
    }

    /// Isolates the polymorphic rule from independent language rules.
    fn verdict(&self, cache: &ParseCache) -> Option<NoiseFilter> {
        let snippets = collect_snippets(&self.members, &self.sources, DART, cache)?;
        super::is_polymorphic_signature_cluster(&snippets, &self.sources, &self.languages, cache)
            .then_some(NoiseFilter::Polymorphic)
    }

    /// The combined verdict, including independent language-specific rules.
    fn all_noise_verdict(&self, cache: &ParseCache) -> Option<NoiseFilter> {
        is_noise_pattern(&self.members, &self.sources, &self.languages, cache)
    }
}

/// [CLONE-NOISE-POLYMORPHIC-SIGNATURE] / #331: template-stamped widget
/// scaffolds are framework-mandated mirrors — every member resolves to
/// the sole `@override build` behind a class shell, the name is shared,
/// the bodies differ in shape, and the marker proves the contract the
/// scan never reaches. The polymorphic filter must convict the
/// component so it never surfaces as duplication.
/// The stamped bodies as one cross-file component, each wrapped by `wrap`.
fn stamped_component(wrap: impl Fn(&'static str) -> String) -> Component {
    let bodies: Vec<String> = STAMPED_BODIES.iter().map(|body| wrap(body)).collect();
    Component::across_files(&bodies)
}

#[test]
fn framework_stamped_dart_widget_scaffolds_are_convicted_by_the_override_marker() {
    let component = stamped_component(widget_scaffold);
    assert_eq!(
        component.verdict(&ParseCache::new()),
        Some(NoiseFilter::Polymorphic),
        "a whole-class Dart view must resolve its sole @override build as \
         the polymorphic subject, so the framework-mandated scaffold is \
         convicted instead of surfacing as duplication"
    );
}

/// The marker is the proof. The same classes without `@override`
/// implement nothing the index cannot see, so removing the marker must
/// leave the component unconvicted by the polymorphic rule. The independent
/// Flutter rule is tested separately below.
#[test]
fn the_same_scaffolds_without_override_markers_are_not_convicted() {
    let component = stamped_component(widget_scaffold_without_marker);
    assert_eq!(
        component.verdict(&ParseCache::new()),
        None,
        "without an override marker the polymorphic rule has no contract proof"
    );
}

/// [CLONE-NOISE-DART-WIDGET-SCAFFOLD] Flutter scaffolds have a separate noise rule.
#[test]
fn known_widget_scaffolding_uses_its_language_rule_without_an_override_marker() {
    let component = stamped_component(widget_scaffold_without_marker);
    assert_eq!(component.verdict(&ParseCache::new()), None);
    assert_eq!(
        component.all_noise_verdict(&ParseCache::new()),
        Some(NoiseFilter::LanguageSpecific)
    );
}

/// [CLONE-NOISE-POLYMORPHIC-SIGNATURE] Unknown bases do not prove a contract.
#[test]
fn ordinary_subclasses_without_contract_proof_are_not_convicted() {
    let bodies: Vec<String> = STAMPED_BODIES
        .iter()
        .map(|body| scaffold(body, GENERIC_BASE, NO_MARKER))
        .collect();
    let component = Component::across_files(&bodies);
    assert_eq!(component.verdict(&ParseCache::new()), None);
    assert_eq!(component.all_noise_verdict(&ParseCache::new()), None);
}

/// A copy-pasted override is never suppressed: the conviction requires
/// bodies that differ in normalised shape, so byte-identical overrides
/// must surface no matter what the marker says.
#[test]
fn byte_identical_overrides_are_not_convicted() {
    let bodies: Vec<String> = ["Text(\"alpha\")", "Text(\"alpha\")"]
        .iter()
        .map(|body| widget_scaffold(body))
        .collect();
    let component = Component::across_files(&bodies);
    assert_eq!(
        component.verdict(&ParseCache::new()),
        None,
        "the filter requires differing bodies; a byte-identical override \
         pair is genuine copy-paste and must keep surfacing"
    );
}

/// Work-counter gate (#700): when member 0 and member 1 have different
/// function names, polymorphic filtering must stop at member 1 and must not
/// hash any function body.
#[test]
fn polymorphic_filter_short_circuits_on_first_name_mismatch_without_body_digests() {
    const FAMILY_MEMBERS: usize = 32;
    const MAX_SUBJECTS: usize = 2;
    let bodies: Vec<String> = (0..FAMILY_MEMBERS)
        .map(|idx| {
            format!(
                "class Example{idx} extends StatelessWidget {{\n\
                 \x20 @override\n\
                 \x20 Widget method_{idx}(BuildContext context) {{\n\
                 \x20   return Text(\"v{idx}\");\n\
                 \x20 }}\n\
                 }}\n"
            )
        })
        .collect();
    let component = Component::across_files(&bodies);
    let cache = ParseCache::new();
    assert_eq!(component.verdict(&cache), None);
    assert!(
        cache.subject_entries() <= MAX_SUBJECTS,
        "expected <= {MAX_SUBJECTS} subject resolutions, got {}",
        cache.subject_entries()
    );
    assert_eq!(
        cache.body_digest_entries(),
        0,
        "body digests must not be computed before names agree"
    );
}

/// Work-counter gate (#700): once two same-named members show differing body
/// digests, remaining members need no body digest walks.
#[test]
fn polymorphic_filter_stops_hashing_bodies_after_first_difference() {
    const FAMILY_MEMBERS: usize = 16;
    const EXPECTED_BODY_WALKS: usize = 2;
    let bodies: Vec<String> = (0..FAMILY_MEMBERS)
        .map(|idx| {
            let expr = if idx == 0 {
                "Text(\"alpha\")".to_owned()
            } else {
                format!("Column(children: [Text(\"v{idx}\")])")
            };
            widget_scaffold(&expr)
        })
        .collect();
    let component = Component::across_files(&bodies);
    let cache = ParseCache::new();
    assert_eq!(component.verdict(&cache), Some(NoiseFilter::Polymorphic));
    assert_eq!(
        cache.body_digest_entries(),
        EXPECTED_BODY_WALKS,
        "only the first differing pair needs body digests"
    );
}

/// Work-counter gate (#700/#616): when every subject carries an override marker
/// or when any subject has no declared base (free function), the polymorphic
/// filter already knows its answer and must never trigger a corpus-wide
/// `ContractIndex` build.
#[test]
fn polymorphic_override_and_free_functions_skip_contract_index_build() {
    let override_component = stamped_component(widget_scaffold);
    let override_cache = ParseCache::new();
    assert_eq!(
        override_component.verdict(&override_cache),
        Some(NoiseFilter::Polymorphic)
    );
    assert_eq!(
        override_cache.contract_index_count(),
        0,
        "all-@override clusters already prove a contract without building ContractIndex"
    );

    let free_bodies: Vec<String> = STAMPED_BODIES
        .iter()
        .map(|body| {
            format!("Widget build(BuildContext context) {{ return MaterialApp(home: {body}); }}\n")
        })
        .collect();
    let free_component = Component::across_files(&free_bodies);
    let free_cache = ParseCache::new();
    assert_eq!(free_component.verdict(&free_cache), None);
    assert_eq!(
        free_cache.contract_index_count(),
        0,
        "free functions have no bases and must fail before building ContractIndex"
    );
}

/// Implementing files beside the two contract files. The totals cover a
/// language whose file count is an exact multiple of the build's 16-file
/// chunk (16, 32, 48, 64), one short of it, one past it, and the 50 the
/// test first shipped with: a claim past the last chunk must never count
/// as a finished chunk ([CLONE-NOISE-POLYMORPHIC-CONTRACT]).
const IMPLEMENTING_FILE_COUNTS: [usize; 7] = [13, 14, 15, 30, 46, 48, 62];
/// Fresh builds per file count: every build races four workers afresh.
const BUILDS_PER_COUNT: usize = 25;
/// Files that declare the contracts every implementing file derives from.
const CONTRACT_FILES: usize = 2;

/// One Dart corpus: a root contract, a contract deriving from it, and
/// `implementing` classes deriving from that one.
fn contract_corpus(
    implementing: usize,
) -> (HashMap<FileId, Vec<u8>>, HashMap<FileId, &'static str>) {
    let mut registry = FileRegistry::new();
    let contracts = [
        "abstract class RootContract { void handle(); }\n".to_owned(),
        "abstract class MidContract extends RootContract { void render(); }\n".to_owned(),
    ];
    let implementations = (0..implementing).map(|idx| {
        format!(
            "class Impl{idx} extends MidContract {{ void handle() {{}} void own_{idx}() {{}} }}\n"
        )
    });
    let sources: HashMap<FileId, Vec<u8>> = contracts
        .into_iter()
        .chain(implementations)
        .enumerate()
        .map(|(idx, source)| {
            (
                registry.register(format!("file_{idx}.dart").into()),
                source.into_bytes(),
            )
        })
        .collect();
    let languages = sources.keys().map(|&file_id| (file_id, DART)).collect();
    (sources, languages)
}

/// Differential parity test: the parallel `ContractIndex::build` gives the
/// same transitive `declares` answers as the serial build, for every file
/// count around the chunk boundary and on every one of many fresh builds.
#[test]
fn parallel_contract_index_matches_serial_build() {
    use super::super::contract_index::ContractIndex;
    for implementing in IMPLEMENTING_FILE_COUNTS {
        let (sources, languages) = contract_corpus(implementing);
        assert_eq!(sources.len(), implementing + CONTRACT_FILES);
        let mut files: Vec<(FileId, &[u8])> = sources
            .iter()
            .map(|(fid, src)| (*fid, src.as_slice()))
            .collect();
        files.sort_unstable_by_key(|(fid, _)| *fid);
        let serial = ContractIndex::build_serial(&files, DART, &ParseCache::new());
        let last = format!("Impl{}", implementing - 1).into_bytes();
        let own_last = format!("own_{}", implementing - 1).into_bytes();
        let questions: [(&[u8], &[u8]); 9] = [
            (b"MidContract", b"handle"),
            (b"MidContract", b"render"),
            (b"MidContract", b"missing"),
            (b"RootContract", b"handle"),
            (b"RootContract", b"render"),
            (b"Impl0", b"handle"),
            (b"Impl0", b"own_0"),
            (&last, &own_last),
            (&last, b"own_0"),
        ];
        assert!(serial.declares(&[b"Impl0".to_vec()], b"handle"));
        assert!(serial.declares(&[b"Impl0".to_vec()], b"own_0"));
        assert!(serial.declares(std::slice::from_ref(&last), &own_last));
        assert!(!serial.declares(std::slice::from_ref(&last), b"missing"));
        for build in 0..BUILDS_PER_COUNT {
            let parallel = ContractIndex::build(&sources, &languages, DART, &ParseCache::new());
            for (base, method) in questions {
                let bases = vec![base.to_vec()];
                assert_eq!(
                    parallel.declares(&bases, method),
                    serial.declares(&bases, method),
                    "{} files, build {build}: does {} declare {}",
                    sources.len(),
                    String::from_utf8_lossy(base),
                    String::from_utf8_lossy(method)
                );
            }
        }
    }
}
