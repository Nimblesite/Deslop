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

## [LSH-SIGNATURE-INTERN] Each distinct signature is stored once

Vendored and generated sources repeat the same code many times, and repeated code has the same signature. On the vendored Flutter sources 1,912,485 fingerprints carry 1,154,703 distinct signatures, so a plain list keeps about 370 MB of copies. A segment therefore keeps each distinct signature once, in a pool, and each fingerprint keeps a 4-byte index into it. Reading a fingerprint's signature returns exactly the value a plain list would return, in the same order, so banding, the pair gate and copy recovery see no difference and the report is byte-identical.

Edits keep that promise. Inserting or replacing records interns the new signatures; removing records compacts the pool once it holds values no record points at, so a segment never stores more signatures than a plain list of its records would.

`SignatureSegment` in `crates/deslop-index/src/signature_segment.rs` implements this; the corpus (`pipeline/corpus.rs`) and the session store (`pipeline/session/store.rs`) hold their signatures in it. The tests in `signature_segment/tests.rs` assert the read-back rows and the stored count, never memory or time.

## [LSH-SIGNATURE-SLOT-CODES] A stored slot is a short code for its value

A slot holds the smallest hash of the k-grams under a subtree, and a corpus has few different k-grams, so one slot position takes few different values: at most 7,227 on osprey, across 749,680 stored signatures. Each of the 128 positions therefore numbers its values in the order they first appear, and a stored signature holds the number in two bytes instead of the value in four. Two codes at one position are equal exactly when the values are, and equality is all that band keys, Jaccard estimates and copy recovery ask of a slot. The coding is lossless, so every report is byte-identical.

- **Codes past two bytes.** A segment that needs a code above 65,535 stores all its rows in four bytes. Rows of either width compare correctly with each other.
- **Edits do not grow the numbering for good.** Once it holds more than twice the codes in use at the last sweep, plus 16 per position, codes no signature uses are dropped and the rest renumbered.

`SlotCodes` in `crates/deslop-index/src/slot_codes.rs` implements this. Its Kani harnesses prove, over arbitrary values, that codes are equal exactly when values are, that a sweep keeps codes distinct and dense, and that the sweep limit bounds the numbering. The `memory_live` target's `resting.rs` holds a session's resting heap to a fixed number of bytes per function.
