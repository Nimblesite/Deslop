//! Render-carried cache for incremental noise-split, noise-filter, declaration-family,
//! escape-hatch, and generated-banner verdicts across live edits (#616).
//!
//! Reads hit the immutable `previous` maps lock-free; only entries touched by
//! the current render are copied into `next`, giving automatic GC of retired
//! clusters on every edit while keeping steady memory bounded.

use std::{
    collections::{HashMap, HashSet},
    hash::BuildHasher,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use super::{
    family::restrict,
    snippets::{locked, ParseCache},
    NoiseFilter,
};
use crate::{fingerprint::Fingerprint, pair::FusedCluster, state::FileId};

/// Relative member positions (`0..fused.members.len()`) per kept split family.
/// `None` means the cluster passed through `noise_verbatim_split` unchanged.
type SplitFamilies = Option<Box<[Box<[usize]>]>>;

/// Result of consulting the carried noise-verdict cache for one member set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CarriedNoiseHit {
    /// No valid carried verdict exists; caller must evaluate the filters.
    Miss,
    /// Carried verdict is provably valid for this render (`None` = not noise).
    Hit(Option<NoiseFilter>),
}

/// Compact carried verdicts stored on `PairLedger` between live renders (#616).
#[derive(Debug, Default)]
pub(crate) struct CarriedNoiseCache {
    /// Carried `noise_verbatim_split` outcomes by member digest.
    noise_splits: HashMap<[u8; 32], SplitFamilies>,
    /// Carried `is_noise_pattern` verdicts by member digest.
    is_noise: HashMap<[u8; 32], Option<NoiseFilter>>,
    /// Carried `is_single_file_declaration_family` verdicts by member digest.
    decl_family: HashMap<[u8; 32], bool>,
    /// Carried `escapes_as_copy` verdicts by `(member digest, filter)`.
    escapes: HashMap<([u8; 32], NoiseFilter), bool>,
    /// Carried `ReportHide::is_generated_output` verdicts by file handle.
    generated_banners: HashMap<FileId, bool>,
}

impl CarriedNoiseCache {
    /// Drops slack hash-table capacity before the cache rests on `PairLedger`
    /// ([LIVE-SCHEDULER-HEAP-STEADY]).
    fn shrink_to_fit(&mut self) {
        self.noise_splits.shrink_to_fit();
        self.is_noise.shrink_to_fit();
        self.decl_family.shrink_to_fit();
        self.escapes.shrink_to_fit();
        self.generated_banners.shrink_to_fit();
    }
}

/// Per-render carried-cache state attached to [`ParseCache`] on live sessions.
pub(super) struct CarriedNoisePass {
    /// Immutable verdicts from the previous render (lock-free reads).
    previous: Option<CarriedNoiseCache>,
    /// Files added, edited, or removed since the previous render.
    changed_files: HashSet<FileId>,
    /// Languages whose corpus-wide `ContractIndex` changed since the previous render.
    dirty_contract_languages: HashSet<&'static str>,
    /// Live `noise_verbatim_split` outcomes collected for the next render.
    next_splits: Mutex<HashMap<[u8; 32], SplitFamilies>>,
    /// Live `is_noise_pattern` verdicts collected for the next render.
    next_noise: Mutex<HashMap<[u8; 32], Option<NoiseFilter>>>,
    /// Live `is_single_file_declaration_family` verdicts for the next render.
    next_decl: Mutex<HashMap<[u8; 32], bool>>,
    /// Live `escapes_as_copy` verdicts for the next render.
    next_escapes: Mutex<HashMap<([u8; 32], NoiseFilter), bool>>,
    /// Live `ReportHide::is_generated_output` verdicts for the next render.
    next_banners: Mutex<HashMap<FileId, bool>>,
    /// Count of clusters that missed `previous.noise_splits` and ran `split_one`.
    splits_evaluated: AtomicUsize,
}

impl CarriedNoisePass {
    /// Opens a live carried-cache pass over `previous` and the mutation masks.
    fn new(
        previous: Option<CarriedNoiseCache>,
        changed_files: HashSet<FileId>,
        dirty_contract_languages: HashSet<&'static str>,
    ) -> Self {
        Self {
            previous,
            changed_files,
            dirty_contract_languages,
            next_splits: Mutex::new(HashMap::new()),
            next_noise: Mutex::new(HashMap::new()),
            next_decl: Mutex::new(HashMap::new()),
            next_escapes: Mutex::new(HashMap::new()),
            next_banners: Mutex::new(HashMap::new()),
            splits_evaluated: AtomicUsize::new(0),
        }
    }

    /// True when none of `members` lives in a file mutated since the previous render.
    fn members_unchanged(&self, members: &[Fingerprint]) -> bool {
        !members
            .iter()
            .any(|member| self.changed_files.contains(&member.file_id))
    }

    /// True when `language`'s corpus-wide `ContractIndex` did not change.
    fn contract_clean(&self, language: &'static str) -> bool {
        !self.dirty_contract_languages.contains(language)
    }

    /// Extracts the shrunk `next` cache for storage on `PairLedger`.
    fn take_next(&self) -> CarriedNoiseCache {
        let mut cache = CarriedNoiseCache {
            noise_splits: std::mem::take(&mut *locked(&self.next_splits)),
            is_noise: std::mem::take(&mut *locked(&self.next_noise)),
            decl_family: std::mem::take(&mut *locked(&self.next_decl)),
            escapes: std::mem::take(&mut *locked(&self.next_escapes)),
            generated_banners: std::mem::take(&mut *locked(&self.next_banners)),
        };
        cache.shrink_to_fit();
        cache
    }
}

/// Feeds one [`Fingerprint`]'s exact identity fields into `hasher`.
fn hash_fingerprint(hasher: &mut blake3::Hasher, fp: &Fingerprint) {
    let _h = hasher
        .update(&fp.file_id.raw().to_le_bytes())
        .update(&(fp.byte_range.start as u64).to_le_bytes())
        .update(&(fp.byte_range.end as u64).to_le_bytes())
        .update(&(fp.node_count as u64).to_le_bytes())
        .update(&fp.hash);
}

/// Deterministic `blake3` digest over an ordered member slice.
fn members_digest(members: &[Fingerprint]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let _len = hasher.update(&(members.len() as u64).to_le_bytes());
    for member in members {
        hash_fingerprint(&mut hasher, member);
    }
    *hasher.finalize().as_bytes()
}

/// Deterministic `blake3` digest over indexed members without allocating a `Vec`.
fn indexed_members_digest(indices: &[usize], fingerprints: &[Fingerprint]) -> Option<[u8; 32]> {
    let mut hasher = blake3::Hasher::new();
    let _len = hasher.update(&(indices.len() as u64).to_le_bytes());
    for &index in indices {
        hash_fingerprint(&mut hasher, fingerprints.get(index)?);
    }
    Some(*hasher.finalize().as_bytes())
}

/// Returns the shared language id of indexed members, or `None` when mixed/empty.
fn indexed_uniform_language<S: BuildHasher>(
    indices: &[usize],
    fingerprints: &[Fingerprint],
    file_languages: &HashMap<FileId, &'static str, S>,
) -> Option<&'static str> {
    let first = file_languages.get(&fingerprints.get(*indices.first()?)?.file_id)?;
    indices
        .iter()
        .all(|&idx| {
            fingerprints
                .get(idx)
                .and_then(|fp| file_languages.get(&fp.file_id))
                == Some(first)
        })
        .then_some(*first)
}

/// Encodes `replacement` clusters as relative positions into `fused.members`.
fn relative_split_families(
    fused: &FusedCluster,
    replacement: &[FusedCluster],
) -> Option<Box<[Box<[usize]>]>> {
    let pos_of: HashMap<usize, usize> = fused
        .members
        .iter()
        .enumerate()
        .map(|(pos, &member_idx)| (member_idx, pos))
        .collect();
    if pos_of.len() != fused.members.len() {
        return None;
    }
    let families: Option<Vec<Box<[usize]>>> = replacement
        .iter()
        .map(|sub| {
            sub.members
                .iter()
                .map(|member_idx| pos_of.get(member_idx).copied())
                .collect::<Option<Vec<usize>>>()
                .map(Vec::into_boxed_slice)
        })
        .collect();
    families.map(Vec::into_boxed_slice)
}

/// Rebuilds the split replacement for `fused` from cached relative member positions.
fn reconstruct_split(fused: &FusedCluster, outcome: &SplitFamilies) -> Option<Vec<FusedCluster>> {
    let Some(families) = outcome else {
        return Some(vec![fused.clone()]);
    };
    families
        .iter()
        .map(|positions| {
            let indices: Option<Vec<usize>> = positions
                .iter()
                .map(|&pos| fused.members.get(pos).copied())
                .collect();
            indices.map(|members| restrict(fused, &members))
        })
        .collect()
}

impl ParseCache {
    /// Creates a parse cache configured to reuse and record carried live-edit
    /// verdicts (#616).
    pub(crate) fn carrying(
        previous: Option<CarriedNoiseCache>,
        changed_files: HashSet<FileId>,
        dirty_contract_languages: HashSet<&'static str>,
    ) -> Self {
        let mut cache = Self::new();
        cache.carried = Some(CarriedNoisePass::new(
            previous,
            changed_files,
            dirty_contract_languages,
        ));
        cache
    }

    /// Extracts the compact next-render cache once the render finishes.
    pub(crate) fn take_carried_noise(&self) -> Option<CarriedNoiseCache> {
        self.carried.as_ref().map(CarriedNoisePass::take_next)
    }

    /// Count of clusters that ran `split_one` rather than reusing a carried split.
    pub(crate) fn noise_splits_evaluated(&self) -> Option<usize> {
        self.carried
            .as_ref()
            .map(|pass| pass.splits_evaluated.load(Ordering::Relaxed))
    }

    /// Computes `members`'s digest only when this cache carries live verdicts.
    pub(super) fn carried_members_digest(&self, members: &[Fingerprint]) -> Option<[u8; 32]> {
        self.carried.as_ref().map(|_| members_digest(members))
    }

    /// Reuses a carried `noise_verbatim_split` outcome for `fused` when valid.
    pub(super) fn reuse_noise_split<S: BuildHasher>(
        &self,
        fused: &FusedCluster,
        fingerprints: &[Fingerprint],
        file_languages: &HashMap<FileId, &'static str, S>,
    ) -> Option<Vec<FusedCluster>> {
        let pass = self.carried.as_ref()?;
        let previous = pass.previous.as_ref()?;
        if fused.members.iter().any(|&idx| {
            fingerprints
                .get(idx)
                .is_none_or(|fp| pass.changed_files.contains(&fp.file_id))
        }) {
            return None;
        }
        if indexed_uniform_language(&fused.members, fingerprints, file_languages)
            .is_some_and(|lang| !pass.contract_clean(lang))
        {
            return None;
        }
        let digest = indexed_members_digest(&fused.members, fingerprints)?;
        let outcome = previous.noise_splits.get(&digest)?;
        let rebuilt = reconstruct_split(fused, outcome)?;
        let _prev = locked(&pass.next_splits).insert(digest, outcome.clone());
        Some(rebuilt)
    }

    /// Records a freshly evaluated `noise_verbatim_split` outcome for the next render.
    pub(super) fn record_noise_split(
        &self,
        fused: &FusedCluster,
        replacement: Option<&[FusedCluster]>,
        fingerprints: &[Fingerprint],
    ) {
        let Some(pass) = self.carried.as_ref() else {
            return;
        };
        let _prev = pass.splits_evaluated.fetch_add(1, Ordering::Relaxed);
        let Some(digest) = indexed_members_digest(&fused.members, fingerprints) else {
            return;
        };
        let outcome = match replacement {
            None => None,
            Some(clusters) => {
                let Some(encoded) = relative_split_families(fused, clusters) else {
                    return;
                };
                Some(encoded)
            }
        };
        let _replaced = locked(&pass.next_splits).insert(digest, outcome);
    }

    /// Reuses a carried `is_noise_pattern` verdict when members and contracts are clean.
    pub(super) fn reuse_noise_verdict(
        &self,
        digest: [u8; 32],
        members: &[Fingerprint],
        language: &'static str,
    ) -> CarriedNoiseHit {
        let Some(pass) = self.carried.as_ref() else {
            return CarriedNoiseHit::Miss;
        };
        let Some(previous) = pass.previous.as_ref() else {
            return CarriedNoiseHit::Miss;
        };
        if !pass.contract_clean(language) || !pass.members_unchanged(members) {
            return CarriedNoiseHit::Miss;
        }
        let Some(&verdict) = previous.is_noise.get(&digest) else {
            return CarriedNoiseHit::Miss;
        };
        let _prev = locked(&pass.next_noise).insert(digest, verdict);
        CarriedNoiseHit::Hit(verdict)
    }

    /// Records a freshly evaluated `is_noise_pattern` verdict for the next render.
    pub(super) fn record_noise_verdict(&self, digest: [u8; 32], verdict: Option<NoiseFilter>) {
        let Some(pass) = self.carried.as_ref() else {
            return;
        };
        let _prev = locked(&pass.next_noise).insert(digest, verdict);
    }

    /// Reuses a carried `is_single_file_declaration_family` verdict when unchanged.
    pub(super) fn reuse_decl_family(
        &self,
        digest: [u8; 32],
        members: &[Fingerprint],
    ) -> Option<bool> {
        let pass = self.carried.as_ref()?;
        let previous = pass.previous.as_ref()?;
        if !pass.members_unchanged(members) {
            return None;
        }
        let &verdict = previous.decl_family.get(&digest)?;
        let _prev = locked(&pass.next_decl).insert(digest, verdict);
        Some(verdict)
    }

    /// Records a freshly evaluated `is_single_file_declaration_family` verdict.
    pub(super) fn record_decl_family(&self, digest: [u8; 32], verdict: bool) {
        let Some(pass) = self.carried.as_ref() else {
            return;
        };
        let _prev = locked(&pass.next_decl).insert(digest, verdict);
    }

    /// Reuses a carried `escapes_as_copy` verdict when every member file is unchanged.
    pub(super) fn reuse_escapes(
        &self,
        digest: [u8; 32],
        members: &[Fingerprint],
        filter: NoiseFilter,
    ) -> Option<bool> {
        let pass = self.carried.as_ref()?;
        let previous = pass.previous.as_ref()?;
        if !pass.members_unchanged(members) {
            return None;
        }
        let &verdict = previous.escapes.get(&(digest, filter))?;
        let _prev = locked(&pass.next_escapes).insert((digest, filter), verdict);
        Some(verdict)
    }

    /// Records a freshly evaluated `escapes_as_copy` verdict.
    pub(super) fn record_escapes(&self, digest: [u8; 32], filter: NoiseFilter, verdict: bool) {
        let Some(pass) = self.carried.as_ref() else {
            return;
        };
        let _prev = locked(&pass.next_escapes).insert((digest, filter), verdict);
    }

    /// Reuses a carried `ReportHide::is_generated_output` verdict for an unchanged file.
    pub(crate) fn reuse_generated_banner(&self, file_id: FileId) -> Option<bool> {
        let pass = self.carried.as_ref()?;
        let previous = pass.previous.as_ref()?;
        if pass.changed_files.contains(&file_id) {
            return None;
        }
        let &generated = previous.generated_banners.get(&file_id)?;
        let _prev = locked(&pass.next_banners).insert(file_id, generated);
        Some(generated)
    }

    /// Records a freshly evaluated `ReportHide::is_generated_output` verdict.
    pub(crate) fn record_generated_banner(&self, file_id: FileId, generated: bool) {
        let Some(pass) = self.carried.as_ref() else {
            return;
        };
        let _prev = locked(&pass.next_banners).insert(file_id, generated);
    }
}
