# Token signatures

## [PIPELINE-SIGNATURE-FOLD] Construct signatures once per parsed tree

The token signature pass folds each normalized tree from its leaves upward. A parent combines its children's MinHash slots and the k-grams crossing their boundaries; sibling windows use the same composition. A grammar wrapper and its child can have the same byte range, so the fold also matches each fingerprint's structural node count; a rare same-range, same-count ambiguity is resolved by the fingerprint hash. The result must match the reference top-down token construction byte for byte. Parsed-file signatures are persisted with the fingerprints and consumed by the render pass; a change to their meaning invalidates old cache entries. Explicit cross-language signatures remain a separate render-time projection under [CONFIG-CROSS-LANGUAGE].

`crates/deslop-core/src/pipeline/signatures.rs` and its `fold` module implement the fold. `fold_signatures_match_the_top_down_construction` checks equivalence to the reference construction.

## [PIPELINE-SIGNATURE-FALLBACK] A missing token signature stays fingerprint-scoped

When a range cannot resolve to tokens, or the token stream is shorter than the configured k-gram width, derive the fallback from the fingerprint hash and byte range. Unrelated empty or too-short streams must not share a signature merely because both have no k-grams. Hash offsets as fixed-width little-endian values so persisted signatures do not depend on the host architecture.

`fallback_signature` in `crates/deslop-core/src/pipeline/signatures.rs` implements this rule. `too_short_streams_stay_fingerprint_scoped`, `issue_86_unresolvable_ranges_are_fingerprint_scoped`, and `fallback_signature_slots_are_architecture_independent` in its `tests.rs` pin distinct ranges, unresolved views, and stable slot bytes.

## [LSH-SIGNATURE-SLOT-WIDTH] Signatures are built in 64 bits and stored in 32

Every fingerprint keeps a 128-slot MinHash signature for the whole session, because banding and the pair gate read them about 10⁸ times a run. At 8 bytes a slot that is 1 KB per fingerprint: 1.04 GB of osprey's 1.07 M fingerprints, most of what the language server held at rest. A signature is therefore built and folded in 64-bit slots, exactly as before, and stored as each slot's low 32 bits. Two slots whose 64-bit minima differ agree after narrowing with probability 2⁻³², so band collisions and Jaccard estimates are the 64-bit draw's: no new random draw, no shifted threshold. Band keys are the four stored rows, 16 bytes. The parse-store blob writes 4-byte slots under a new magic, so blobs with 8-byte slots are a plain miss.

`narrow` and `minhash_wide` in `crates/deslop-core/src/lsh.rs` implement this; the fold in `pipeline/signatures/fold.rs` stays 64-bit until it emits. `fallback_signature_slots_are_architecture_independent` pins the stored slot values, and the corpus comparison against the last release ([CORPUS-SCORE-COMPARE]) must move no judged pair.
