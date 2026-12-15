//! Rendering methods for [`super::PipelineSession`].
//!
//! [`PipelineSession::render`] drives the full LSH → embedding →
//! clustering → ranking → report pipeline over the session's canonical
//! corpus store, borrowing every input in place
//! ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE]): the flat fingerprint,
//! signature, and tree slices come straight from
//! [`super::store::CorpusStore`], already in workspace-relative-path
//! order ([PIPELINE-DETERMINISM]). A render pass owns no copy of any
//! corpus state — the audited flatten-per-render copy duplicated
//! ~157 MiB of signature bytes alone on the benchmark corpus.

use std::{collections::HashSet, time::Instant};

use super::{
    super::{
        config::PipelineConfig,
        embedding_pass::{run_embedding_pass, CorpusView},
    },
    pair_ledger::{PairLedger, StoreChanges},
    verdicts::{CarriedVerdicts, VerdictPass},
    PipelineSession,
};
use crate::{
    cluster_filters::{split_noise_verbatim_families, split_structural_families, ParseCache},
    error::CoreError,
    pair::cluster_by_transitive_closure,
    report::{render_report_with_hidden, CacheStats, HiddenClusterMeta, Report, ReportInputs},
};

#[path = "copy_recovery.rs"]
mod copy_recovery;
#[path = "information.rs"]
mod information;
#[path = "lazy_trees.rs"]
mod lazy_trees;
#[path = "stage_ledger.rs"]
mod stage_ledger;

use lazy_trees::LazyTrees;
use stage_ledger::StageLedger;

/// The post-split outputs handed into cluster materialisation: clone
/// clusters, shape families (as fingerprints), and informational candidates.
type Partitioned = (
    Vec<crate::pair::FusedCluster>,
    Vec<Vec<crate::fingerprint::Fingerprint>>,
    Vec<crate::pair::FusedCluster>,
);

impl PipelineSession {
    /// Runs clustering + ranking + rendering over the current
    /// in-memory corpus. Returns a freshly rendered [`Report`].
    ///
    /// [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] The pass pairs from the previous render's
    /// ledger and the store's changes since; a failed pass leaves no
    /// ledger, so the next one pairs from scratch.
    pub(super) fn render(
        &mut self,
        config: &PipelineConfig<'_>,
        last_pass_stats: CacheStats,
    ) -> Result<Report, CoreError> {
        let previous = self.pair_ledger.take();
        let changes = self.store.take_changes();
        let dirty_contracts = std::mem::take(&mut self.dirty_contract_languages);
        // [LIVE-SCHEDULER-MEMORY-CEILING] Over the ceiling the previous
        // ledger is dropped here, before the pass allocates anything.
        let shed = self.over_memory_ceiling();
        let previous = previous.filter(|_| !shed);
        let (report, hidden, ledger) = self.render_pass(
            config,
            last_pass_stats,
            previous,
            shed,
            &changes,
            dirty_contracts,
        )?;
        self.last_hidden = hidden;
        self.pair_ledger = ledger;
        Ok(report)
    }

    /// [LIVE-SCHEDULER-MEMORY-CEILING] Whether this edit-taking session's
    /// process holds more than its configured ceiling; logs both figures
    /// when it does.
    fn over_memory_ceiling(&self) -> bool {
        let ceiling = self.exclusion.live_memory_ceiling_mib();
        let over = crate::observe::footprint_mib()
            .filter(|footprint| self.takes_edits && *footprint > ceiling);
        if let Some(footprint) = over {
            tracing::warn!(
                footprint_mib = footprint,
                ceiling_mib = ceiling,
                "live memory ceiling reached"
            );
        }
        over.is_some()
    }

    /// One render over the current corpus, and the pair ledger the next
    /// live pass carries.
    fn render_pass(
        &self,
        config: &PipelineConfig<'_>,
        last_pass_stats: CacheStats,
        previous: Option<PairLedger>,
        shed: bool,
        changes: &StoreChanges,
        dirty_contracts: HashSet<&'static str>,
    ) -> Result<(Report, Vec<HiddenClusterMeta>, Option<PairLedger>), CoreError> {
        // [PIPELINE-INCREMENTAL-ANALYSIS-REUSE] Per-language signatures
        // arrive with the store — built at parse/load time, or attached
        // from the parse store on a cache hit — so the render pass
        // constructs none of them, and borrows rather than copies.
        let fingerprints = self.store.fingerprints();
        let signatures = self.store.signatures();
        // [PERF-FLUTTER-TODO-PAIRS] The LSH pass streams its band
        // collisions straight into the admission-gated candidate
        // construction — no materialised pair vector, no per-pair
        // candidate objects for pairs the survival gate refuses.
        let mut ledger = StageLedger::default();
        // [PIPELINE-INCREMENTAL-ANALYSIS-TREES] Trees parse on first use, so
        // an edit parses only the files whose pairs it re-measures.
        let trees = LazyTrees::new(&self.sources, &self.file_languages, &self.parsers);
        let stage_started = Instant::now();
        let PairingOutcome {
            mut pairs,
            embedding_outcome,
            pair_ledger,
            fed,
            carried,
            carried_noise,
        } = self.build_candidate_pairs(config, &signatures, previous, shed, changes, &trees)?;
        // One parse cache for the whole render: the noise split, the
        // ranked build, and the report materialisation all key member
        // analyses by `(file, range)`, so sharing the cache makes each
        // analysis a single computation per run ([PERF-FLUTTER-TODO-CORPUS]).
        // Edit-taking sessions also carry noise/banner verdicts across edits (#616).
        let parse_cache = if pair_ledger.is_some() {
            ParseCache::carrying(carried_noise, changes.touched.clone(), dirty_contracts)
        } else {
            ParseCache::new()
        };
        self.store.anchors().publish(&pairs, fingerprints);
        ledger.record("candidate_pairs", fed, pairs.len(), stage_started);
        // Rescue annotates exact high-overlap candidates before ranking
        // builds its memoising pair measurer. A live edit measures only
        // the pairs it could have changed ([PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS]).
        let mut verdicts = VerdictPass::new(carried, pair_ledger.is_some());
        trees.recall(verdicts.take_function_runs());
        let stage_started = Instant::now();
        // One exact-clone context serves the rescue and, later, the
        // cluster fold: both read the same candidate pairs.
        let rescue_context = crate::overlap::RescueContext::new(
            &pairs,
            fingerprints,
            &trees,
            &self.sources,
            &self.file_languages,
            usize::try_from(self.min_nodes).unwrap_or(usize::MAX),
        );
        let measured = self.rescue_carrying(&mut pairs, &trees, &rescue_context, &mut verdicts)?;
        ledger.record(
            "shared_subtree_rescue",
            measured,
            pairs.len(),
            stage_started,
        );
        let judge = super::pair_compare::ClusterKindMeasurer::new(
            self,
            fingerprints,
            &trees,
            &embedding_outcome.pairs,
            &pairs,
            rescue_context,
        );
        let (fused_clusters, shape_families, informational_candidates) =
            self.partition_and_split(pairs, &trees, &parse_cache, &mut ledger, &mut verdicts)?;
        let ranked = information::RankedInputs {
            fingerprints,
            clones: &fused_clusters,
            information: &informational_candidates,
            trees: &trees,
        };
        let clusters = self.ranked_clusters(&ranked, &judge, &mut ledger, &mut verdicts)?;
        verdicts.function_runs_answered(trees.function_runs());
        let pair_ledger = pair_ledger.map(|ledger| ledger.with_verdicts(verdicts.finish()));
        // A file the corpus build parsed that no longer parses would leave a
        // measurement without its tree: fail the render, never guess.
        if let Some(language) = trees.failure() {
            return Err(CoreError::ParseFailed { language });
        }
        tracing::info!(
            ranked_clusters = clusters.len(),
            fingerprints = fingerprints.len(),
            trees_parsed = trees.parsed(),
            trees_available = trees.files(),
            footprint_mib = crate::observe::footprint_mib(),
            threads_spawned = crate::state::threads_spawned(),
            "render complete"
        );
        ledger.log_summary();
        // The report reads clusters and sources, never the measuring
        // state: the trees, the pair judge and the pre-rank clusters go
        // before it is built, so the two never share the pass's peak
        // ([LIVE-SCHEDULER-HEAP-PASS-PEAK]).
        drop(judge);
        drop(fused_clusters);
        drop(informational_candidates);
        drop(trees);
        let (report, hidden) = self.render_final_report(
            &clusters,
            &shape_families,
            embedding_outcome.provenance,
            last_pass_stats,
            &parse_cache,
        )?;
        let pair_ledger =
            pair_ledger.map(|ledger| ledger.with_noise_cache(parse_cache.take_carried_noise()));
        Ok((report, hidden, pair_ledger))
    }

    /// Assembles [`ReportInputs`] and renders the final ranked [`Report`].
    fn render_final_report(
        &self,
        clusters: &[crate::cluster::Cluster],
        shape_families: &[Vec<crate::fingerprint::Fingerprint>],
        embedding_provenance: Option<crate::report::EmbeddingProvenance>,
        cache_stats: CacheStats,
        parse_cache: &ParseCache,
    ) -> Result<(Report, Vec<HiddenClusterMeta>), CoreError> {
        let files_skipped = self
            .skipped_files
            .iter()
            .map(|(path, reason)| crate::report::SkippedFile {
                path: super::store::relative_path_key(path, &self.root)
                    .display()
                    .to_string(),
                reason: reason.clone(),
            })
            .collect();
        render_report_with_hidden(ReportInputs {
            clusters,
            shape_families,
            registry: &self.registry,
            file_languages: &self.file_languages,
            files_analysed: self.files_analysed,
            files_skipped,
            min_nodes: self.min_nodes,
            scan_root: &self.root,
            exclusion: &self.exclusion,
            parsers: &self.parsers,
            embedding_provenance,
            cache_stats,
            sources: &self.sources,
            analysed_lines: &self.analysed_lines,
            boilerplate_ranges: &self.boilerplate_ranges,
            diff: self.diff_scope.as_ref(),
            parse_cache,
        })
    }

    /// Runs the per-edge content gate, transitive closure and
    /// verbatim-subgroup split after shared-subtree rescue — the middle of
    /// the render pipeline, extracted so [`PipelineSession::render`]
    /// stays under the size bar.
    fn partition_and_split(
        &self,
        mut pairs: Vec<crate::pair::CandidatePair>,
        trees: &dyn crate::ast::TreeSource,
        parse_cache: &ParseCache,
        ledger: &mut StageLedger,
        verdicts: &mut VerdictPass,
    ) -> Result<Partitioned, CoreError> {
        let fingerprints = self.store.fingerprints();
        // [CLONE-NOISE-VERBATIM-SUBGROUP-FAMILY] The shape family: every
        // member the saturated candidates connect *before* the content
        // gate decides which edges weld. Noise conviction reads this
        // family; admission below still decides the clusters.
        let stage_started = Instant::now();
        let recovery_input = pairs.len();
        let shape_families = cluster_by_transitive_closure(&pairs);
        let recovery = self.recover_copy_pairs(
            &mut pairs,
            &shape_families,
            fingerprints,
            trees,
            parse_cache,
            verdicts,
        )?;
        let walked = recovery.walked;
        verdicts.families_recovered(&shape_families, recovery);
        verdicts.recovered(
            pairs.get(recovery_input..).unwrap_or_default(),
            fingerprints,
        );
        ledger.record(
            "shape_families_and_copy_recovery",
            walked,
            pairs.len(),
            stage_started,
        );
        let stage_started = Instant::now();
        let judged = self.gate_carrying(&mut pairs, trees, parse_cache, verdicts)?;
        ledger.record("pair_content_gate", judged, pairs.len(), stage_started);
        let rescue_output = pairs.len();
        let stage_started = Instant::now();
        let fused_clusters = cluster_by_transitive_closure(&pairs);
        ledger.record(
            "transitive_closure",
            rescue_output,
            fused_clusters.len(),
            stage_started,
        );
        // The surviving discovery edges moved into the components, so
        // the flat pair list's last use is behind us — ~600 MB of
        // candidate pairs on a corpus-scale run, freed before the
        // memory-hungry measurement stages ([PERF-FLUTTER-TODO-MEMORY]).
        drop(pairs);
        // [PIPELINE-CLUSTER-ELECT] A token bridge may not fuse two distinct
        // structural families into one component that then reports
        // neither: split welded components per structural family.
        let stage_started = Instant::now();
        let split_input = fused_clusters.len();
        let fused_clusters =
            split_structural_families(fused_clusters, fingerprints, &self.file_languages);
        ledger.record(
            "structural_family_split",
            split_input,
            fused_clusters.len(),
            stage_started,
        );
        // [CLONE-NOISE-VERBATIM-SUBGROUP] Partition a noise family off
        // the byte-identical copy it swept up *before* signals are
        // measured, so the surviving cluster is measured, bucketed and
        // ranked from exactly the occurrences it kept. A component the
        // noise filters do not suppress is handed on untouched.
        let stage_started = Instant::now();
        let noise_total = fused_clusters.len();
        let fused_clusters = split_noise_verbatim_families(
            &fused_clusters,
            fingerprints,
            &self.sources,
            &self.file_languages,
            parse_cache,
        )?;
        let noise_input = parse_cache.noise_splits_evaluated().unwrap_or(noise_total);
        ledger.record(
            "noise_verbatim_split",
            noise_input,
            fused_clusters.len(),
            stage_started,
        );
        let (clones, families) =
            attach_shape_families(fused_clusters, &shape_families, fingerprints);
        Ok((clones, families, shape_families))
    }

    /// The LSH/pair construction half of the render: builds the candidate
    /// pairs, reading trees first only in cross-language audit mode.
    fn build_candidate_pairs(
        &self,
        config: &PipelineConfig<'_>,
        signatures: &crate::lsh::SignatureIndex<'_>,
        previous: Option<PairLedger>,
        shed: bool,
        changes: &StoreChanges,
        trees: &LazyTrees<'_>,
    ) -> Result<PairingOutcome, crate::CoreError> {
        let fingerprints = self.store.fingerprints();
        let cross_language = self.exclusion.allows_cross_language_comparison();
        let view = CorpusView {
            fingerprints,
            sources: &self.sources,
        };
        let embedding_outcome = run_embedding_pass(config, &view)?;
        // [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] Only a session that takes
        // edits keeps a ledger, and only bucket-explained pairs can be
        // re-paired per bucket: embedding and cross-language pairs, and
        // every one-shot run, pair the whole corpus on the lean path.
        let batch =
            shed || !self.takes_edits || cross_language || !embedding_outcome.pairs.is_empty();
        if batch {
            let audit_trees: Option<&dyn crate::ast::TreeSource> = cross_language.then_some(trees);
            let pairs = self.whole_corpus_pairs(signatures, audit_trees, &embedding_outcome);
            return Ok(PairingOutcome {
                pairs,
                embedding_outcome,
                pair_ledger: None,
                fed: signatures.len(),
                carried: None,
                carried_noise: None,
            });
        }
        let live = self.live_pairs(previous, changes, signatures)?;
        Ok(PairingOutcome {
            pairs: live.pairs,
            embedding_outcome,
            pair_ledger: Some(live.ledger),
            fed: live.fed,
            carried: live.carried,
            carried_noise: live.carried_noise,
        })
    }
}

/// Everything the LSH/pair-construction half of a render produces for
/// the measurement stages ([PERF-FLUTTER-TODO-MEMORY]).
struct PairingOutcome {
    /// The admission-gated candidate pairs.
    pairs: Vec<crate::pair::CandidatePair>,
    /// The embedding pass outcome (empty when embeddings are off).
    embedding_outcome: crate::pipeline::embedding_pass::EmbeddingOutcome,
    /// The ledger the next live pass carries, when this pass kept one.
    pair_ledger: Option<PairLedger>,
    /// Records whose pairs this pass computed.
    fed: usize,
    /// The previous render's per-pair verdicts this pass may reuse.
    carried: Option<CarriedVerdicts>,
    /// The previous render's carried noise and banner verdicts (#616).
    carried_noise: Option<crate::cluster_filters::CarriedNoiseCache>,
}

/// [CLONE-NOISE-VERBATIM-SUBGROUP-FAMILY] Stamps each admitted component
/// with the shape family it was admitted out of and materialises the
/// families' members for the report's family-level noise verdict.
///
/// Every admitted pair is a pre-gate pair, so a component's first member
/// names its family; a component that resolves to none stays `None` and
/// is judged on its own, exactly as before.
fn attach_shape_families(
    mut admitted: Vec<crate::pair::FusedCluster>,
    shape_families: &[crate::pair::FusedCluster],
    fingerprints: &[crate::fingerprint::Fingerprint],
) -> (
    Vec<crate::pair::FusedCluster>,
    Vec<Vec<crate::fingerprint::Fingerprint>>,
) {
    let family_of: std::collections::HashMap<usize, usize> = shape_families
        .iter()
        .enumerate()
        .flat_map(|(family, shape)| shape.members.iter().map(move |member| (*member, family)))
        .collect();
    for component in &mut admitted {
        component.shape_family = component
            .members
            .first()
            .and_then(|member| family_of.get(member))
            .copied();
    }
    let members = shape_families
        .iter()
        .map(|shape| {
            shape
                .members
                .iter()
                .filter_map(|member| fingerprints.get(*member).cloned())
                .collect()
        })
        .collect();
    (admitted, members)
}
