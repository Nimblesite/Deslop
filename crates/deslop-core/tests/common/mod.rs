//! Shared fixture-copy helpers for the live-feature E2E suites, declared
//! once by `suite.rs` ([TEST-ONE-BINARY]). This keeps the per-test files
//! small and prevents byte-identical fixture plumbing from being duplicated
//! across the `live`-gated suites (`live.rs`, `issue_117.rs`).

pub(crate) mod census;
pub(crate) mod clusters;
pub(crate) mod live_edits;
pub(crate) mod merge;
pub(crate) mod ranked;
pub(crate) mod report_fixture;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{anyhow, Context, Result};
use deslop_core::Report;
use tracing::{
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    Event, Level, Metadata, Subscriber,
};

/// Returns the absolute fixture path used by the CLI tests.
pub(crate) fn fixture(name: &str) -> PathBuf {
    deslop_test_support::fixtures::cli_fixture(name)
}

/// Counts live cluster occurrences whose path contains `component` as a
/// whole path component. Component matching, never substring, so `pkg`
/// cannot be satisfied by an unrelated `pkg_twin` sibling — the
/// prefix-eviction guard for #223 and the ignore-tree guard for #287.
pub(crate) fn occurrences_with_component(report: &Report, component: &str) -> usize {
    report
        .clusters
        .iter()
        .flat_map(|cluster| cluster.occurrences.iter())
        .filter(|occurrence| {
            occurrence
                .path
                .components()
                .any(|part| part.as_os_str() == component)
        })
        .count()
}

/// Copies the fixture tree into a temp dir so destructive edits never
/// pollute the source repo.
pub(crate) fn copy_fixture(name: &str) -> Result<tempfile::TempDir> {
    let src = fixture(name);
    let dir = tempfile::tempdir().context("tempdir")?;
    deslop_test_support::copy_tree(&src, dir.path())?;
    Ok(dir)
}

/// Builds an [`AnalysisSession`] over `root` at `min_nodes = 15` with a
/// deterministic [`StubProvider`] — the shared preamble behind every
/// live-feature suite. Extracted because the three-line
/// `Arc::new(StubProvider::new())` → `AnalysisSession::new(.., 15, false,
/// None, provider)` pairing is an `identical` cluster in Deslop's own
/// report; new suites reuse this instead of adding a copy.
#[cfg(feature = "live")]
pub(crate) fn live_session(root: &Path) -> Result<deslop_core::live::AnalysisSession> {
    live_session_at(root, DEFAULT_LIVE_MIN_NODES)
}

/// The `min_nodes` floor every live suite uses unless it is testing the
/// floor itself.
#[cfg(feature = "live")]
pub(crate) const DEFAULT_LIVE_MIN_NODES: u32 = 15;

/// Builds an [`AnalysisSession`] over `root` at `min_nodes`, backed by
/// the deterministic [`StubProvider`]. The `min_nodes`-varying twin of
/// [`live_session`], for the suites that pin a different floor.
#[cfg(feature = "live")]
pub(crate) fn live_session_at(
    root: &Path,
    min_nodes: u32,
) -> Result<deslop_core::live::AnalysisSession> {
    let provider = Arc::new(deslop_core::embedding::test_support::StubProvider::new());
    deslop_core::live::AnalysisSession::new(root.to_path_buf(), min_nodes, false, None, provider)
        .context("session")
}

/// Thread-safe accumulator of `tracing` events captured during a pipeline run.
#[derive(Clone, Debug, Default)]
pub(crate) struct CapturedEvents {
    pub(crate) events: Arc<Mutex<Vec<CapturedEvent>>>,
}

impl CapturedEvents {
    /// Records a single captured event, ignoring a poisoned mutex.
    pub(crate) fn push(&self, event: CapturedEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
    }

    /// Returns the number of captured events (`0` if the mutex is poisoned).
    pub(crate) fn len(&self) -> usize {
        self.events.lock().map_or(0, |events| events.len())
    }

    /// Returns the first event whose message equals `message`.
    pub(crate) fn event(&self, message: &str) -> Result<CapturedEvent> {
        self.events(message)?
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("missing event {message:?}; captured: {:?}", self.all()))
    }

    /// Returns every captured event whose message equals `message`.
    pub(crate) fn events(&self, message: &str) -> Result<Vec<CapturedEvent>> {
        let events = self
            .events
            .lock()
            .map_err(|_| anyhow!("captured events mutex poisoned"))?;
        Ok(events
            .iter()
            .filter(|event| event.message() == Some(message))
            .cloned()
            .collect())
    }

    /// Returns a snapshot of every captured event in capture order.
    pub(crate) fn all(&self) -> Vec<CapturedEvent> {
        self.events.lock().map_or_default(|events| events.clone())
    }
}

/// A single `tracing` event reduced to the fields the suites assert against.
#[derive(Clone, Debug)]
pub(crate) struct CapturedEvent {
    pub(crate) target: String,
    pub(crate) level: String,
    pub(crate) fields: BTreeSet<String>,
    pub(crate) values: BTreeMap<String, String>,
}

impl CapturedEvent {
    /// The numeric field `name`, or which record lacks it.
    pub(crate) fn count(&self, name: &str) -> Result<u64> {
        self.values
            .get(name)
            .ok_or_else(|| anyhow!("the record has no {name}: {self:?}"))?
            .parse()
            .with_context(|| format!("{name} is not a count"))
    }

    /// Returns the event's `message` field, if present.
    pub(crate) fn message(&self) -> Option<&str> {
        self.values.get("message").map(String::as_str)
    }

    /// Reports whether every name in `required` was recorded on this event.
    pub(crate) fn has_fields(&self, required: &[&str]) -> bool {
        required.iter().all(|field| self.fields.contains(*field))
    }
}

/// Reports whether `metadata` belongs to the crate under observation.
/// One predicate shared by the capture and the interest anchor, so the
/// two can never disagree about which callsites stay enabled.
fn observes_core_target(metadata: &Metadata<'_>) -> bool {
    metadata.target().starts_with("deslop_core")
}

/// A process-global `tracing` default whose only job is to sit in the
/// callsite registry so no `deslop_core` callsite can ever cache
/// `Interest::never` ([PIPELINE-OBSERVABILITY-STAGES], gh #435).
///
/// `tracing`'s callsite interest is computed lazily on first hit,
/// against the dispatchers registered at that instant, and cached
/// process-wide. A sibling test's pipeline running concurrently — with
/// no subscriber anywhere in the registry — can first-hit a callsite
/// while a capture test's scoped `with_default` rebuild is in flight,
/// caching `never` and silencing that `tracing::info!` for every later
/// test in the process. Anchoring an always-enabled global default
/// before the first capture makes every interest computation see at
/// least one enabled dispatcher, so the poisoned state is unreachable.
/// Threads without a scoped capture dispatch here and the event is
/// discarded, exactly as `NoSubscriber` discarded it before.
/// Installs a non-recording [`CaptureSubscriber`] as the process-global default
/// exactly once. A later `set_global_default` from another harness
/// would be refused by `tracing`, and that is fine — any enabled global
/// keeps the interest cache honest; this one is only the guarantee.
fn anchor_callsite_interest() {
    static ANCHOR: std::sync::Once = std::sync::Once::new();
    ANCHOR.call_once(|| {
        let _already_set =
            tracing::subscriber::set_global_default(CaptureSubscriber::interest_anchor());
    });
}

/// An in-process `tracing::Subscriber` that records `deslop_core` events.
#[derive(Debug)]
pub(crate) struct CaptureSubscriber {
    pub(crate) captured: CapturedEvents,
    record_events: bool,
}

impl CaptureSubscriber {
    /// Builds a subscriber that pushes into the shared `captured` buffer.
    pub(crate) fn new(captured: CapturedEvents) -> Self {
        anchor_callsite_interest();
        Self {
            captured,
            record_events: true,
        }
    }

    /// Keeps callsites enabled without retaining events from other tests.
    fn interest_anchor() -> Self {
        Self {
            captured: CapturedEvents::default(),
            record_events: false,
        }
    }
}

impl Subscriber for CaptureSubscriber {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        observes_core_target(metadata)
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        if !self.record_events {
            return;
        }
        let mut visitor = FieldCollector::default();
        event.record(&mut visitor);
        self.captured.push(CapturedEvent {
            target: event.metadata().target().to_owned(),
            level: level_name(*event.metadata().level()),
            fields: visitor.fields,
            values: visitor.values,
        });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

/// Renders a `tracing::Level` as its canonical uppercase name (e.g. `WARN`).
pub(crate) fn level_name(level: Level) -> String {
    level.as_str().to_owned()
}

/// A `tracing::field::Visit` that flattens recorded fields into string maps.
#[derive(Default)]
pub(crate) struct FieldCollector {
    pub(crate) fields: BTreeSet<String>,
    pub(crate) values: BTreeMap<String, String>,
}

impl FieldCollector {
    /// Records `field` under both the field-name set and the value map.
    pub(crate) fn record_value(&mut self, field: &Field, value: String) {
        let name = field.name().to_owned();
        let _inserted = self.fields.insert(name.clone());
        let _previous = self.values.insert(name, value);
    }
}

impl Visit for FieldCollector {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let raw = format!("{value:?}");
        let normalized = raw
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(&raw)
            .to_owned();
        self.record_value(field, normalized);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_value(field, value.to_owned());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.record_value(field, value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.record_value(field, value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.record_value(field, value.to_string());
    }
}

/// Minimum subtree size shared by the refactor E2E suites — matches
/// the LSP server default so the same clusters appear on both
/// surfaces ([AUTOFIX-EXTRACT-TESTING]).
pub(crate) const REFACTOR_MIN_NODES: u32 = 30;

/// Resolves a golden file under the LSP code-action fixture directory
/// ([AUTOFIX-EXTRACT-TESTING] golden location), shared with the LSP
/// E2E suite.
pub(crate) fn refactor_golden(name: &str) -> PathBuf {
    deslop_test_support::fixtures::code_action_golden(name)
}

/// Runs the full analysis pipeline over a fixture workspace with the
/// refactor suites' settings (embeddings off, incremental off).
pub(crate) fn analyse_refactor_fixture(root: &Path) -> Result<deslop_core::report::Report> {
    deslop_core::run(&deslop_core::PipelineConfig {
        root: root.to_path_buf(),
        min_nodes: REFACTOR_MIN_NODES,
        config_path: None,
        embedding: refactor_embedding_settings(),
        incremental: false,
    })
    .map_err(|error| anyhow!("pipeline failed: {error}"))
}

/// Initialises a live pipeline session over a fixture workspace with
/// the refactor suites' settings.
pub(crate) fn refactor_pipeline_session(
    root: &Path,
) -> Result<(deslop_core::PipelineSession, deslop_core::report::Report)> {
    deslop_core::PipelineSession::initialise(
        root.to_path_buf(),
        REFACTOR_MIN_NODES,
        false,
        None,
        refactor_embedding_settings(),
    )
    .map_err(|error| anyhow!("session init failed: {error}"))
}

/// The refactor suites' embedding policy: off, no provider.
fn refactor_embedding_settings() -> deslop_core::EmbeddingSettings<'static> {
    deslop_core::EmbeddingSettings {
        mode: deslop_core::EmbeddingMode::Off,
        provider: None,
        batch_yield: None,
        progress: None,
    }
}
