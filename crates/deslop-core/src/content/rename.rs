//! Type-2 rename evidence ([TECH-PMATCH-BAKER], [FUSED-CONTENT-GATE],
//! [REPAIR-RENAME-LITERAL-ECHO]).
//!
//! One product per member pair:
//! `pooled_coverage * anchor_weight`, where the literal positions in
//! the pool are gh #409's subject and the anchor mass is gh #410's. A literal renamed *alongside the symbol it names* is part
//! of the rename, not evidence against it: `"OrderService"` renamed to
//! `"UserService"` with the `OrderService` symbol is the rename done
//! *thoroughly*, and counting it as a differing literal inverted the
//! score — the half-finished rename outscored the complete one
//! (`crates/deslop/tests/rename_literal_monotonicity.rs`). Such an
//! **echo** is recognised by content, never by coincidence: the
//! literal's bytes must transform into the partner's bytes exactly by
//! the same substitution the identifier bijection explains, and the echo
//! then corroborates that substitution the way a repeated identifier
//! occurrence would.

use std::{
    collections::{BTreeMap, HashMap},
    hash::BuildHasher,
};

use literal_echo::{affirming_literal_count, literal_echoes, LiteralEchoes};

use super::{
    frontier::{frontiers_aligned, population, MemberContent, Population},
    vacuous_share,
};
use crate::{buckets::CONTENT_SUPPORT_FLOOR, content::PairScope, state::FileId};

/// Literal echoes of a rename, and the byte transform that proves one.
mod literal_echo;

/// Minimum occurrences of a substituted identifier pair before it counts
/// as rename evidence ([TECH-PMATCH-BAKER]). In Baker's prev-encoding a
/// parameter symbol's first occurrence matches anything and constrains
/// nothing; only repetition carries binding proof — sibling scaffolding
/// gets one consistent substitution for free from its own subject name.
/// A literal echo of the substitution counts toward this bar (#409): the
/// echo is a second independent position witnessing the same mapping.
const RENAME_CORROBORATION_MIN_OCCURRENCES: usize = 2;

/// The contradiction-free rename test ([FUSED-CONTENT-GATE-RENAME]).
mod consistent;

/// The modal bijection and the per-pair corroboration ledger.
mod corroboration;

pub(super) use corroboration::{Corroboration, ModalBijection};

/// Both rename axes of one pair — the Type-2 evidence and the
/// contradiction-free rename test — from one reading of the aligned
/// frontiers ([FUSED-CONTENT-GATE-ORDER]). The pair is `(0.0, false)`
/// when the frontiers do not align.
pub(super) fn rename_axes<S: BuildHasher>(
    canonical: &MemberContent,
    member: &MemberContent,
    sources: &HashMap<FileId, Vec<u8>, S>,
    scope: PairScope,
) -> (f64, bool) {
    if !frontiers_aligned(canonical, member) {
        return (0.0, false);
    }
    let (id_total, id_sub, lit_total, lit_sub) = count_aligned_populations(canonical, member);
    if id_sub == 0 {
        return (
            zero_id_sub_rename_consistency(canonical, member, id_total, lit_total, lit_sub, scope),
            false,
        );
    }
    let inputs = RenameInputs::measure(canonical, member, sources);
    let mapping = rename_mapping(
        &inputs.identifiers,
        &inputs.id_counts,
        &inputs.id_bijection,
        &inputs.echoes.per_substitution,
    );
    let consistency = rename_consistency_with(&inputs, &mapping, scope);
    let consistent =
        consistent::is_consistent(canonical, member, sources, scope, &inputs, &mapping);
    (consistency, consistent)
}

/// Counts aligned identifier and literal positions (total and differing) in one
/// allocation-free pass over the aligned frontiers.
fn count_aligned_populations(
    canonical: &MemberContent,
    member: &MemberContent,
) -> (usize, usize, usize, usize) {
    let (mut id_total, mut id_sub, mut lit_total, mut lit_sub) =
        (0_usize, 0_usize, 0_usize, 0_usize);
    for (left, right) in canonical.keys.iter().zip(member.keys.iter()) {
        if left.population == Population::Identifier && right.population == Population::Identifier {
            id_total = id_total.saturating_add(1);
            if left.key != right.key {
                id_sub = id_sub.saturating_add(1);
            }
        } else if left.population == Population::Literal && right.population == Population::Literal
        {
            lit_total = lit_total.saturating_add(1);
            if left.key != right.key {
                lit_sub = lit_sub.saturating_add(1);
            }
        }
    }
    (id_total, id_sub, lit_total, lit_sub)
}

/// Computes `rename_consistency` when every aligned identifier matches
/// byte-for-byte (`id_sub == 0`), avoiding identifier bijections, echo search,
/// and consistent-rename checks completely.
fn zero_id_sub_rename_consistency(
    canonical: &MemberContent,
    member: &MemberContent,
    id_total: usize,
    lit_total: usize,
    lit_sub: usize,
    scope: PairScope,
) -> f64 {
    let mapping = RenameMapping {
        constrained: id_total,
        explained: id_total,
        identity: id_total,
        renamed: 0,
        corroborated: 0,
    };
    let affirming = lit_total.saturating_sub(lit_sub);
    let constrained = if lit_sub <= 1 {
        affirming
    } else {
        let differing: Vec<(u64, u64)> = canonical
            .keys
            .iter()
            .zip(member.keys.iter())
            .filter(|(left, right)| {
                left.population == Population::Literal
                    && right.population == Population::Literal
                    && left.key != right.key
            })
            .map(|(left, right)| (left.key, right.key))
            .collect();
        affirming.saturating_add(constrained_differing_literals(&differing))
    };
    let literals = LiteralEvidence {
        aligned: lit_total,
        constrained,
        affirming,
    };
    score_literal_evidence(&literals, &mapping, scope)
}

/// Counts differing literal pairs that are repeated or inconsistent under their
/// own modal bijection ([FUSED-CONTENT-GATE-PARAMETER]).
fn constrained_differing_literals(differing: &[(u64, u64)]) -> usize {
    let counts = pair_counts(differing.iter().copied());
    let bijection = ModalBijection::from_counts(&counts);
    differing
        .iter()
        .filter(|keys| {
            !bijection.explains(keys)
                || counts.get(keys).copied().unwrap_or_default()
                    >= RENAME_CORROBORATION_MIN_OCCURRENCES
        })
        .count()
}

/// What every rename measure reads of one aligned pair, measured once:
/// the aligned literal positions, the literal echoes of the identifier
/// bijection, the aligned identifier key pairs, and their bijection/counts.
pub(super) struct RenameInputs {
    /// Aligned positions where both members carry a literal.
    positions: Vec<LiteralPosition>,
    /// Literal echoes of bijection-explained identifier substitutions.
    echoes: LiteralEchoes,
    /// Aligned identifier key pairs.
    identifiers: Vec<(u64, u64)>,
    /// Occurrence count per substituted identifier pair.
    id_counts: BTreeMap<(u64, u64), usize>,
    /// Modal bijection over substituted identifier pairs.
    id_bijection: ModalBijection,
}

impl RenameInputs {
    /// Builds shared rename inputs for an aligned pair with at least one
    /// substituted identifier.
    fn measure<S: BuildHasher>(
        canonical: &MemberContent,
        member: &MemberContent,
        sources: &HashMap<FileId, Vec<u8>, S>,
    ) -> Self {
        let positions = literal_positions(canonical, member);
        let identifiers = population(&canonical.keys, &member.keys, Population::Identifier);
        let id_counts = pair_counts(
            identifiers
                .iter()
                .filter(|(left, right)| left != right)
                .copied(),
        );
        let id_bijection = ModalBijection::from_counts(&id_counts);
        let echoes = literal_echoes(canonical, member, sources, &positions, &id_bijection);
        Self {
            positions,
            echoes,
            identifiers,
            id_counts,
            id_bijection,
        }
    }
}

/// Computes Type-2 rename consistency from pre-built [`RenameInputs`] and [`RenameMapping`].
fn rename_consistency_with(
    inputs: &RenameInputs,
    mapping: &RenameMapping,
    scope: PairScope,
) -> f64 {
    let literals = LiteralEvidence::measure(&inputs.positions, &inputs.echoes, mapping);
    score_literal_evidence(&literals, mapping, scope)
}

/// Scores pooled coverage and anchor-mass weight from literal and identifier evidence.
fn score_literal_evidence(
    literals: &LiteralEvidence,
    mapping: &RenameMapping,
    scope: PairScope,
) -> f64 {
    if literals.affirming == 0 && literals.constrained > 0 {
        return 0.0;
    }
    let anchors = literals
        .affirming
        .saturating_add(mapping.anchors(scope, literals.aligned));
    let coverage = literals.coverage(mapping, scope);
    coverage * evidence_weight(coverage, anchors)
}

/// The pair's aligned literal positions, split into what the coverage
/// must explain and what it does explain ([FUSED-CONTENT-GATE],
/// [FUSED-CONTENT-GATE-PARAMETER]).
struct LiteralEvidence {
    /// Every aligned literal position, whatever it says.
    aligned: usize,
    /// Positions the coverage must explain — see
    /// [`LiteralEvidence::measure`].
    constrained: usize,
    /// Positions that affirm the copy: preserved bytes or an echo of a
    /// bijection-explained substitution.
    affirming: usize,
}

impl LiteralEvidence {
    /// Measures one pair's literal positions.
    ///
    /// A preserved literal and a literal echo affirm the copy at the
    /// position itself. A drifted literal that echoes nothing
    /// contradicts the *rename* the identifier bijection claims, so it
    /// is constrained and unexplained — the `#134` stride family renames
    /// consistently end to end and diverges at one aligned literal, and
    /// that one position is the whole difference between it and a
    /// reportable Type-2 clone.
    ///
    /// [FUSED-CONTENT-GATE-PARAMETER] Where the bijection claims no
    /// rename — no substituted identifier position is corroborated —
    /// there is no claim for a drifted literal to contradict, and
    /// [TECH-PMATCH-BAKER]'s prev-encoding applies to the literal
    /// alphabet exactly as it does to the identifier one: a substitution
    /// seen *once* is an unconstrained wildcard. Two declarations whose
    /// every identifier position is byte-identical and whose literals
    /// each substitute once are one parameterised declaration, and those
    /// literals are its parameters — `csharp-merge-manyholes` keeps
    /// every identifier and every call and substitutes at all twelve
    /// literal positions, which is what `[AUTOFIX-MERGE-GATE]`
    /// independently calls a clone too parameterised to merge
    /// mechanically.
    ///
    /// A *repeated* substitution is not a wildcard. It is the sibling
    /// family's own subject carried through its body — the star-shadow
    /// fixture's `ApplyAlpha` says `"alpha"` three times against
    /// `"dup"` — and it stays constrained, so a sibling that shares a
    /// shape and no byte cannot join the copy it sits beside. An
    /// inconsistent substitution stays constrained too: it contradicts
    /// the parameterisation as surely as it would a rename.
    fn measure(
        positions: &[LiteralPosition],
        echoes: &LiteralEchoes,
        mapping: &RenameMapping,
    ) -> Self {
        let affirming = affirming_literal_count(positions, echoes);
        let constrained = if mapping.renames() || affirming == positions.len() {
            positions.len()
        } else {
            let differing: Vec<(u64, u64)> = positions
                .iter()
                .filter(|(_, (left, right))| left != right)
                .map(|(_, keys)| *keys)
                .collect();
            let counts = pair_counts(differing.iter().copied());
            let bijection = ModalBijection::from_counts(&counts);
            positions
                .iter()
                .filter(|(index, keys)| {
                    keys.0 == keys.1
                        || echoes.positions.contains(index)
                        || !bijection.explains(keys)
                        || counts.get(keys).copied().unwrap_or_default()
                            >= RENAME_CORROBORATION_MIN_OCCURRENCES
                })
                .count()
        };
        Self {
            aligned: positions.len(),
            constrained,
            affirming,
        }
    }

    /// The pooled coverage over this pair's constrained positions.
    ///
    /// A cross-file pair pools the literal and identifier populations
    /// into one share. A same-file pair keeps the stricter min of the
    /// two, matching the promote floor's conservatism: a same-file
    /// rename family is the `#197` sibling shape, and its literal axis
    /// must vouch on its own.
    fn coverage(&self, mapping: &RenameMapping, scope: PairScope) -> f64 {
        if scope.same_file {
            return vacuous_share(self.affirming, self.constrained)
                .min(vacuous_share(mapping.explained, mapping.constrained));
        }
        vacuous_share(
            mapping.explained.saturating_add(self.affirming),
            mapping.constrained.saturating_add(self.constrained),
        )
    }
}

/// One aligned literal position: its frontier index and the two content
/// keys at it. The frontier is walked once per pair and every literal
/// measure reads the result — the affirming count, the echo candidates,
/// and [`LiteralEvidence`].
pub(super) type LiteralPosition = (usize, (u64, u64));

/// Aligned positions where both members carry a literal.
fn literal_positions(canonical: &MemberContent, member: &MemberContent) -> Vec<LiteralPosition> {
    canonical
        .keys
        .iter()
        .zip(member.keys.iter())
        .enumerate()
        .filter(|(_, (left, right))| {
            left.population == Population::Literal && right.population == Population::Literal
        })
        .map(|(index, (left, right))| (index, (left.key, right.key)))
        .collect()
}

/// Rename-mapping evidence over one pair's aligned identifier positions
/// ([TECH-PMATCH-BAKER]), produced by [`rename_mapping`].
struct RenameMapping {
    /// Constrained identifier positions: raw-byte identity (a
    /// fixed-symbol match, witnessed by the position itself), a
    /// substitution that is bidirectionally modal *among the
    /// substituted pairs* and corroborated by repetition, and every
    /// inconsistent position. A consistent substitution seen once is
    /// Baker's unconstrained first occurrence — `prev = 0` matches any
    /// other first occurrence — so it belongs to neither the numerator
    /// nor the denominator: a renamed one-shot declaration name is not
    /// evidence against the clone, and an inconsistent position still
    /// is. The caller pools these with the pair's aligned literal
    /// positions into one coverage share ([FUSED-CONTENT-GATE]).
    constrained: usize,
    /// Explained positions — the identifier anchors [`anchor_weight`]
    /// prices. Identity positions are backed by byte equality at the
    /// position itself; substituted positions by repetition. Wildcards
    /// are backed by nothing and never count.
    explained: usize,
    /// The explained positions whose raw bytes are equal on both sides —
    /// evidence the substitution did not supply.
    identity: usize,
    /// Every substituted position the bijection explains, corroborated
    /// or seen once — the names the copy renamed, which the names it
    /// kept must at least match for the pair to be a rename rather than
    /// a different vocabulary over one shape ([FUSED-CONTENT-GATE-RENAME]).
    renamed: usize,
    /// The renamed positions repetition or an echo corroborates — the
    /// rename's own proof, as opposed to a one-shot substitution that
    /// constrains nothing.
    corroborated: usize,
}

impl RenameMapping {
    /// Whether the pair claims a rename at all: some substituted
    /// identifier position is explained, so a bijection is asserting
    /// that this copy was renamed rather than merely reused.
    fn renames(&self) -> bool {
        self.explained > self.identity
    }

    /// The identifier positions that anchor the proof.
    ///
    /// A window carved from inside a function that carries no literal at
    /// all offers the substitution nothing to contradict — the literal
    /// that would is on the line the window left out — so a substitution
    /// corroborated only by its own repetition cannot anchor it. Its
    /// anchors are the positions the rename did not supply: identity
    /// identifiers ([FUSED-CONTENT-GATE-INTERIOR]). A whole authored
    /// function or module with no literal is judged as before.
    fn anchors(&self, scope: PairScope, aligned_literals: usize) -> usize {
        if scope.interior && aligned_literals == 0 {
            self.identity
        } else {
            self.explained
        }
    }
}

/// Measures [`RenameMapping`] for one pair's identifier positions,
/// classifying each position exactly as [TECH-PMATCH-BAKER]'s
/// prev-encoding constrains it: identity and corroborated substitutions
/// are explained, inconsistent positions are constrained-but-unexplained,
/// and consistent one-shot substitutions are wildcards outside the
/// population. A literal echo counts toward a substitution's
/// corroboration (#409): the echoed literal is a further position
/// witnessing the same mapping.
///
/// The parameter bijection is derived over the *substituted* pairs
/// alone — Baker's fixed symbols and parameters are disjoint alphabets,
/// and collapsed leaves carry no role, so a homonym byte-string (a
/// preserved property name that also names a renamed local) must not
/// let its identity occurrences and its substitution occurrences veto
/// each other in one modal bijection. Identity needs no mapping at all:
/// byte equality at the position is its own witness.
fn rename_mapping(
    identifiers: &[(u64, u64)],
    counts: &BTreeMap<(u64, u64), usize>,
    bijection: &ModalBijection,
    echoes: &BTreeMap<(u64, u64), usize>,
) -> RenameMapping {
    let mut mapping = RenameMapping {
        constrained: 0,
        explained: 0,
        identity: 0,
        renamed: 0,
        corroborated: 0,
    };
    for pair in identifiers {
        let substituted = pair.0 != pair.1;
        if substituted && bijection.explains(pair) {
            mapping.renamed = mapping.renamed.saturating_add(1);
        }
        let occurrences = counts
            .get(pair)
            .copied()
            .unwrap_or_default()
            .saturating_add(echoes.get(pair).copied().unwrap_or_default());
        let corroborated = occurrences >= RENAME_CORROBORATION_MIN_OCCURRENCES;
        if substituted && bijection.explains(pair) && !corroborated {
            continue;
        }
        mapping.constrained = mapping.constrained.saturating_add(1);
        if !substituted || bijection.explains(pair) {
            mapping.explained = mapping.explained.saturating_add(1);
        }
        if !substituted {
            mapping.identity = mapping.identity.saturating_add(1);
        } else if bijection.explains(pair) {
            mapping.corroborated = mapping.corroborated.saturating_add(1);
        }
    }
    mapping
}

/// The aligned positions whose raw bytes differ — [TECH-PMATCH-BAKER]'s
/// parameter alphabet, the population [`rename_mapping`] derives its
/// bijection over.
pub(super) fn substituted_pairs(identifiers: &[(u64, u64)]) -> Vec<(u64, u64)> {
    identifiers
        .iter()
        .filter(|(left, right)| left != right)
        .copied()
        .collect()
}

/// Delegates to the formally verified `deslop_index::gate_math::evidence_weight`
/// so the content gate and recovery index share one exact definition
/// ([FUSED-CONTENT-GATE], [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
fn evidence_weight(consistency: f64, anchors: usize) -> f64 {
    deslop_index::gate_math::evidence_weight(consistency, anchors, CONTENT_SUPPORT_FLOOR)
}

/// Occurrence count per aligned key pair — the corroboration ledger for
/// [`rename_mapping`] and the tally [`corroboration::ModalBijection`] folds.
fn pair_counts(pairs: impl Iterator<Item = (u64, u64)>) -> BTreeMap<(u64, u64), usize> {
    let mut counts: BTreeMap<(u64, u64), usize> = BTreeMap::new();
    for pair in pairs {
        let slot = counts.entry(pair).or_insert(0_usize);
        *slot = slot.saturating_add(1);
    }
    counts
}
