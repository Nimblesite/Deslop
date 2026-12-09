//! [CLONE-NOISE-POLYMORPHIC-CONTRACT] — the boundary of
//! [CLONE-NOISE-POLYMORPHIC-SIGNATURE] suppression.
//!
//! `LedgerSink` declares the abstract `record_entry` both sinks
//! override, so the contract is what forces their signature and
//! statement shape to agree; buckets against blobs, `serialise` against
//! `encode` are the entire behavioural difference. Nothing about an S3
//! sink can be refactored into a GCS sink.
//! `CommonWorker` declares only `__init__` and `stamp`; it does not force
//! `InvoiceWorker.synchronise` and `UserWorker.synchronise` to agree.
//! Their copied bodies must survive the filter despite renamed collaborators.
//! [FUSED-CONTENT-GATE-CALL-TARGET] permits the repeated bijective rename
//! demonstrated by the copied receiver properties.
//!
//! Both directions live in ONE scan so a fix for either can never trade
//! away the other: the contract pair must stay hidden while a copied
//! `synchronise` must surface with its real files, ranges and
//! occurrence count. An empty report satisfies the absence half and
//! fails the presence half, so a detector that went blind cannot pass.

use crate::common::{contract_boundary::ContractBoundaryCase, Result};

/// The fixture holding the contract pair and the copied pair.
const FIXTURE: &str = "python-inherited-contract-boundary";

/// Exercise the original floor and the lower floor introduced by consolidation.
const MIN_NODE_FLOORS: [u32; 2] = [8, 12];

/// The abstract contract forces these signatures to agree.
const CONTRACT_REASON: &str = "`LedgerSink` declares the abstract `record_entry` both sinks \
    override, so the contract forces their signature and statement shape to agree; \
    buckets against blobs, `serialise` against `encode` are the behavioural difference.";

/// Every `.py` file in the fixture.
const FILES_ANALYSED: u64 = 6;

/// The same contract pair and copied pair beside ten padding modules, so
/// the language has exactly sixteen files: one full chunk of the contract
/// index build and nothing left over. An index published before that
/// chunk is read knows no `LedgerSink`, and the contract pair is then
/// reported as a duplicate ([CLONE-NOISE-POLYMORPHIC-CONTRACT]).
const SIXTEEN_FILE_FIXTURE: &str = "python-contract-boundary-sixteen-files";

/// Every `.py` file in the sixteen-file fixture.
const SIXTEEN_FILES_ANALYSED: u64 = 16;

/// Each fixture with the number of files a scan of it analyses.
const FIXTURES: [(&str, u64); 2] = [
    (FIXTURE, FILES_ANALYSED),
    (SIXTEEN_FILE_FIXTURE, SIXTEEN_FILES_ANALYSED),
];

/// The contract implementation that writes to S3 buckets.
const S3_SINK: &str = "s3_sink.py";

/// The contract implementation that writes to GCS blobs.
const GCS_SINK: &str = "gcs_sink.py";

/// The copied clone's canonical half.
const INVOICE_WORKER: &str = "invoice_worker.py";

/// The copied clone's other half.
const USER_WORKER: &str = "user_worker.py";

/// First line of the clone in both files.
const CLONE_FIRST_LINE: u64 = 1;

/// Last line of the clone in both files.
const CLONE_LAST_LINE: u64 = 14;

#[test]
fn an_inherited_method_no_base_declares_is_not_a_contract_implementation() -> Result<()> {
    let cases = FIXTURES
        .into_iter()
        .flat_map(|case| MIN_NODE_FLOORS.map(|min_nodes| (case, min_nodes)));
    for ((fixture, files_analysed), min_nodes) in cases {
        ContractBoundaryCase {
            fixture,
            min_nodes,
            files_analysed,
            contract_pair: [S3_SINK, GCS_SINK],
            contract_reason: CONTRACT_REASON,
            clone_pair: [INVOICE_WORKER, USER_WORKER],
            clone_lines: (CLONE_FIRST_LINE, CLONE_LAST_LINE),
            clone_subject: "the copied `synchronise`",
        }
        .assert()?;
    }
    Ok(())
}
