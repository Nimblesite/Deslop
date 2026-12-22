//! A shard under construction holds each distinct signature once.

use std::path::PathBuf;

use super::{FileWork, ShardWork};
use crate::{
    lsh::{Signature, SIGNATURE_LEN},
    source_facts::SourceFacts,
    state::FileRegistry,
};

/// Files in the shard.
const FILES: usize = 12;
/// Records each file contributes.
const RECORDS: usize = 40;
/// Distinct signatures those records cycle through.
const SHAPES: u32 = 4;

/// The signature of shape `shape`.
fn signature(shape: u32) -> Signature {
    [shape; SIGNATURE_LEN]
}

/// One file's signatures: every shape, over and over.
fn repeats() -> Vec<Signature> {
    (0..SHAPES).cycle().take(RECORDS).map(signature).collect()
}

/// [PERF-FLUTTER-TODO-MEMORY] [LSH-SIGNATURE-INTERN] Repeats are dropped as
/// each file joins its shard, not when the finished shards merge: a raw copy
/// per record until then cost 1.8 GB on Flutter beside the 0.8 GB kept.
#[test]
fn a_shard_never_holds_a_signature_per_record() {
    let mut registry = FileRegistry::new();
    let mut shard = ShardWork::default();
    for index in 0..FILES {
        let work = FileWork {
            file_id: registry.register(PathBuf::from(format!("{index}.js"))),
            source: Vec::new(),
            fingerprints: Vec::new(),
            boilerplate: Vec::new(),
            facts: SourceFacts::default(),
        };
        shard.push(Some((work, repeats())));
        shard.push(None);
        assert_eq!(
            shard.signatures.distinct(),
            repeats()
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            "file {index} repeats shapes the shard already holds"
        );
    }
    assert_eq!(
        shard.files.len(),
        FILES * 2,
        "skipped files keep their place"
    );
    let mut codes = shard.slot_codes;
    let segment = shard.signatures.finish();
    assert_eq!(segment.len(), FILES * RECORDS);
    let expected = std::iter::repeat_with(repeats).take(FILES).flatten();
    for (record, signature) in expected.enumerate() {
        let agreeing = segment
            .get(record)
            .map(|held| held.agreements((&codes.encode(&signature)).into()));
        assert_eq!(
            agreeing.map(usize::try_from),
            Some(Ok(SIGNATURE_LEN)),
            "record {record} still reads its own signature, in order"
        );
    }
}
