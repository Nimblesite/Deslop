//! [PIPELINE-INCREMENTAL-ANALYSIS-TREES] One render's normalised trees,
//! parsed on first use.
//!
//! The session holds sources, never trees: a tree is several times its
//! source, about 0.4 GB on osprey. A full pass reads every file's tree; a
//! live edit re-measures only the pairs it could have changed, so it parses
//! only those pairs' files. Parsing is a pure function of the held bytes, so
//! a tree parsed late is identical to one parsed up front.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
};

use super::super::verdicts::FunctionRuns;
use crate::{
    ast::{ByteRange, NormalizedNode, TreeSource},
    fingerprint::MerkleIndex,
    lang::LanguageParser,
    pipeline::corpus::parser_for_language,
    state::FileId,
};

/// One file's source and its tree, once parsed.
struct Slot<'a> {
    /// The file's language id.
    language: &'static str,
    /// The file's held bytes.
    source: &'a [u8],
    /// The parsed tree; `None` inside when the parse failed.
    tree: OnceLock<Option<NormalizedNode>>,
    /// The tree's Merkle index, built the first time a stage confirms a
    /// fingerprint in it ([PIPELINE-FINGERPRINT-MERKLE-TABLE]); `None`
    /// inside when there is no tree.
    merkle: OnceLock<Option<MerkleIndex>>,
}

/// Trees for one render, parsed the first time a stage asks for one.
pub(super) struct LazyTrees<'a> {
    /// Every analysed file's slot.
    slots: HashMap<FileId, Slot<'a>>,
    /// The session's parsers.
    parsers: &'a [Box<dyn LanguageParser>],
    /// Trees parsed so far.
    parsed: AtomicUsize,
    /// The language of the first parse that failed; the render then fails
    /// rather than measure with a tree missing.
    failure: OnceLock<&'static str>,
    /// Function-run answers the previous render read off unchanged files.
    recalled: OnceLock<FunctionRuns>,
    /// Function-run answers this render gave, for the next one.
    answered: Mutex<FunctionRuns>,
}

impl<'a> LazyTrees<'a> {
    /// Slots for every file that has both held bytes and a language.
    pub(super) fn new(
        sources: &'a HashMap<FileId, Vec<u8>>,
        languages: &HashMap<FileId, &'static str>,
        parsers: &'a [Box<dyn LanguageParser>],
    ) -> Self {
        let slots = sources
            .iter()
            .filter_map(|(file, source)| {
                let language = languages.get(file).copied()?;
                let slot = Slot {
                    language,
                    source: source.as_slice(),
                    tree: OnceLock::new(),
                    merkle: OnceLock::new(),
                };
                Some((*file, slot))
            })
            .collect();
        Self {
            slots,
            parsers,
            parsed: AtomicUsize::new(0),
            failure: OnceLock::new(),
            recalled: OnceLock::new(),
            answered: Mutex::new(FunctionRuns::new()),
        }
    }

    /// Answers function-run questions about unchanged files from `runs`,
    /// the previous render's answers.
    pub(super) fn recall(&self, runs: FunctionRuns) {
        let _first = self.recalled.set(runs);
    }

    /// Every function-run answer known after this render: the ones it gave
    /// and the recalled ones it had no cause to ask again. An answer about
    /// an unchanged file stays true whether or not this render's pairs
    /// reached it, so dropping the unasked ones made the carried set, and
    /// the heap under it, follow which pairs the last edit re-measured
    /// ([LIVE-SCHEDULER-HEAP-STEADY]).
    pub(super) fn function_runs(&self) -> FunctionRuns {
        let mut runs = self
            .answered
            .lock()
            .map_or_default(|mut answered| std::mem::take(&mut *answered));
        for (key, run) in self.recalled.get().into_iter().flatten() {
            let _known = runs.entry(*key).or_insert(*run);
        }
        runs.shrink_to_fit();
        runs
    }

    /// Files this source can parse.
    pub(super) fn files(&self) -> usize {
        self.slots.len()
    }

    /// Trees parsed so far.
    pub(super) fn parsed(&self) -> usize {
        self.parsed.load(Ordering::Relaxed)
    }

    /// The language of the first parse that failed, if any did.
    pub(super) fn failure(&self) -> Option<&'static str> {
        self.failure.get().copied()
    }

    /// Parses one slot's source.
    fn parse(&self, file: FileId, slot: &Slot<'_>) -> Option<NormalizedNode> {
        let _previous = self.parsed.fetch_add(1, Ordering::Relaxed);
        let tree = parser_for_language(self.parsers, slot.language)
            .and_then(|parser| parser.parse_and_normalize(slot.source, file).ok());
        if tree.is_none() {
            let _first = self.failure.set(slot.language);
        }
        tree
    }
}

impl TreeSource for LazyTrees<'_> {
    fn tree(&self, file: FileId) -> Option<&NormalizedNode> {
        let slot = self.slots.get(&file)?;
        slot.tree.get_or_init(|| self.parse(file, slot)).as_ref()
    }

    fn merkle(&self, file: FileId) -> Option<&MerkleIndex> {
        let slot = self.slots.get(&file)?;
        slot.merkle
            .get_or_init(|| self.tree(file).map(MerkleIndex::of))
            .as_ref()
    }

    fn function_run(&self, file: FileId, range: ByteRange, measure: &dyn Fn() -> bool) -> bool {
        let key = (file, range.start, range.end);
        let recalled = self.recalled.get().and_then(|runs| runs.get(&key).copied());
        let run = recalled.unwrap_or_else(measure);
        if let Ok(mut answered) = self.answered.lock() {
            let _previous = answered.insert(key, run);
        }
        run
    }
}
