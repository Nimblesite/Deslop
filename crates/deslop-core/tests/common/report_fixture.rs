//! Renders fabricated clusters through the production report path.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, Result};
use deslop_core::{
    ast::ByteRange,
    cluster::Cluster,
    fingerprint::Fingerprint,
    render_report_with_hidden,
    report::{CacheStats, ParseCache},
    report_metrics::AnalysedSources,
    source_facts::{parse_with_facts, SourceFacts},
    state::{FileId, FileRegistry},
    EmbeddingProvenance, ExclusionConfig, ReportInputs,
};

/// One assembled file: its fixture-relative path and full source.
type AssembledFile<'p> = (&'p str, String);
/// One member's location: its file's path plus its slice of that file.
type MemberSpan<'p> = (&'p str, ByteRange);

/// Groups member snippets into one source per distinct path — the
/// member texts concatenated in order — and returns each member's
/// `(path index, byte slice)` within its assembled file. This is what
/// makes a same-file cluster representable at all: a path cannot carry
/// two different whole-file contents (gh #398).
fn assemble_member_files<'p>(
    snippets: Vec<(&'p str, &str)>,
) -> (Vec<AssembledFile<'p>>, Vec<MemberSpan<'p>>) {
    let mut assembled: Vec<AssembledFile<'p>> = Vec::new();
    let mut spans: Vec<MemberSpan<'p>> = Vec::new();
    for (path, text) in snippets {
        if !assembled.iter().any(|(seen, _)| *seen == path) {
            assembled.push((path, String::new()));
        }
        for (seen, source) in &mut assembled {
            if *seen == path {
                let start = source.len();
                source.push_str(text);
                spans.push((
                    path,
                    ByteRange {
                        start,
                        end: source.len(),
                    },
                ));
            }
        }
    }
    (assembled, spans)
}

/// Shared `render_report_with_hidden` fixture for the report-rendering regression
/// suites (`issue_98_99_108_120_122_thresholds`,
/// `issue_121_pytest_fixture_boilerplate`, `issue_239_csharp_reparse`).
/// Registers
/// sources under one scan root, stamps every file with a single
/// `language`, and renders fabricated clusters through the production
/// [`render_report_with_hidden`] path. Consolidated here from the byte-identical
/// copies previously duplicated per test file (Deslop cluster
/// `a59932844b88648e`).
pub(crate) struct ReportFixture {
    scan_root: PathBuf,
    language: &'static str,
    registry: FileRegistry,
    paths: HashMap<String, FileId>,
    file_languages: HashMap<FileId, &'static str>,
    sources: HashMap<FileId, Vec<u8>>,
    analysed: AnalysedSources,
}

/// The facts the pipeline reads off `source`'s own parse.
fn source_facts(language: &str, source: &str, file_id: FileId) -> SourceFacts {
    deslop_core::pipeline::default_parsers()
        .iter()
        .find(|parser| parser.id() == language)
        .and_then(|parser| parse_with_facts(parser.as_ref(), source.as_bytes(), file_id).ok())
        .map_or_else(SourceFacts::default, |(_, facts)| facts)
}

impl ReportFixture {
    /// Creates an empty fixture whose files all carry `language`.
    pub(crate) fn new(scan_root: &Path, language: &'static str) -> Self {
        Self {
            scan_root: scan_root.to_owned(),
            language,
            registry: FileRegistry::new(),
            paths: HashMap::new(),
            file_languages: HashMap::new(),
            sources: HashMap::new(),
            analysed: HashMap::new(),
        }
    }

    /// Registers `path` with `source` bytes exactly once and returns its
    /// [`FileId`] — the same id on every call for one path, because one
    /// path is one file (gh #398): `FileRegistry::register` appends
    /// unconditionally, and a fixture registering per member forked the
    /// same path into divergent ids, so every same-file cluster reached
    /// the router as cross-file. Re-registering a path with different
    /// bytes is a fixture bug and fails loudly.
    pub(crate) fn file(&mut self, path: &str, source: &str) -> FileId {
        if let Some(existing) = self.paths.get(path) {
            assert_eq!(
                self.sources.get(existing).map(Vec::as_slice),
                Some(source.as_bytes()),
                "fixture path {path} re-registered with different source                  — one path has one content; pass members of one file                  through one `cluster` call or `fingerprint_at` ranges"
            );
            return *existing;
        }
        let file_id = self.registry.register(self.scan_root.join(path));
        let _old = self.paths.insert(path.to_owned(), file_id);
        let _old = self.sources.insert(file_id, source.as_bytes().to_vec());
        let _old = self.file_languages.insert(file_id, self.language);
        let _old = self
            .analysed
            .insert(file_id, source_facts(self.language, source, file_id));
        file_id
    }

    /// Builds a member fingerprint covering `byte_range` of a file
    /// previously registered via [`ReportFixture::file`].
    pub(crate) fn fingerprint_at(
        file_id: FileId,
        byte_range: ByteRange,
        node_count: usize,
        hash_seed: usize,
    ) -> Fingerprint {
        Fingerprint {
            hash: [u8::try_from(hash_seed).unwrap_or(u8::MAX); 32],
            file_id,
            byte_range,
            node_count,
        }
    }

    /// Registers each snippet and returns one mass-only cluster.
    pub(crate) fn cluster(
        &mut self,
        id: &str,
        snippets: Vec<(&str, &str)>,
        node_count: usize,
    ) -> Cluster {
        let (assembled, spans) = assemble_member_files(snippets);
        let registered: Vec<(&str, FileId)> = assembled
            .iter()
            .map(|(path, source)| (*path, self.file(path, source)))
            .collect();
        let mut members = Vec::new();
        for (seed, (path, range)) in spans.iter().enumerate() {
            for (registered_path, file_id) in &registered {
                if registered_path == path {
                    members.push(Self::fingerprint_at(*file_id, *range, node_count, seed));
                }
            }
        }
        Cluster {
            id: id.to_owned(),
            members,
            mass: u64::try_from(node_count)
                .unwrap_or(u64::MAX)
                .saturating_mul(u64::try_from(spans.len().saturating_sub(1)).unwrap_or(u64::MAX)),
            kind: deslop_core::report_fixtures::FIXTURE_KIND,
            shape_family: None,
            fold_families: Vec::new(),
        }
    }

    /// Renders `clusters` through the production report pipeline.
    pub(crate) fn render(&self, clusters: &[Cluster]) -> Result<deslop_core::Report> {
        let exclusion = ExclusionConfig::empty();
        let parse_cache = ParseCache::new();
        render_report_with_hidden(ReportInputs {
            shape_families: &[],
            clusters,
            registry: &self.registry,
            file_languages: &self.file_languages,
            files_analysed: self.sources.len(),
            files_skipped: Vec::new(),
            min_nodes: 15,
            scan_root: &self.scan_root,
            exclusion: &exclusion,
            embedding_provenance: Some(EmbeddingProvenance {
                provider_id: "stub".to_owned(),
                model_id: "report-fixture".to_owned(),
                model_version: "test".to_owned(),
                dimensions: 3,
                attempted_subtrees: self.sources.len(),
                succeeded_subtrees: self.sources.len(),
                indexed_subtrees: self.sources.len(),
                failed_subtrees: 0,
            }),
            cache_stats: CacheStats::default(),
            sources: &self.sources,
            analysed: &self.analysed,
            boilerplate_ranges: &[],
            diff: None,
            parse_cache: &parse_cache,
        })
        .map(|(report, _)| report)
        .map_err(|error| anyhow!("render_report_with_hidden failed: {error}"))
    }
}
