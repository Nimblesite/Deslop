//! The per-file report-hide decision for one render
//! ([EXCLUSION-CONFIG] `report_hide`, [EXCLUSION-GENERATED-BANNER]).
//!
//! A file is hidden when a `report_hide` rule matches its path, or when
//! it opens with a generator's banner. The answer is worked out once per
//! file and read by the occurrence rows and by both halves of the
//! duplication percentage, so none can disagree about which files are
//! hidden.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Mutex,
};

use crate::{
    cluster_filters::locked, config::ExclusionConfig, report_metrics::AnalysedSources,
    state::FileId,
};

/// One source file, as the hide decision sees it.
pub(crate) struct MemberFile<'a> {
    /// Registry identity the decision is remembered under.
    pub(crate) id: FileId,
    /// Absolute path, when the registry still knows the file.
    pub(crate) path: Option<&'a Path>,
    /// Language id the engine analysed the file as.
    pub(crate) language: &'static str,
}

/// Decides which files one render hides.
pub(crate) struct ReportHide<'a> {
    /// `report_hide` path policy.
    exclusion: &'a ExclusionConfig,
    /// What each file's parse learned, its generator's banner included.
    analysed: &'a AnalysedSources,
    /// The answer per file, worked out on first ask.
    decided: Mutex<HashMap<FileId, bool>>,
}

impl<'a> ReportHide<'a> {
    /// Starts one render's decisions with nothing decided.
    pub(crate) fn new(exclusion: &'a ExclusionConfig, analysed: &'a AnalysedSources) -> Self {
        Self {
            exclusion,
            analysed,
            decided: Mutex::new(HashMap::new()),
        }
    }

    /// Whether `file`'s occurrences are hidden: a `report_hide` rule
    /// matches its path, or it opens with a generator's banner. A file
    /// the run holds no facts for stays visible.
    pub(crate) fn hides(&self, file: &MemberFile<'_>) -> bool {
        if let Some(known) = locked(&self.decided).get(&file.id) {
            return *known;
        }
        let hidden = self.path_is_hidden(file) || self.is_generated_output(file.id);
        let _previous = locked(&self.decided).insert(file.id, hidden);
        hidden
    }

    /// Every one of `files` the report hides.
    pub(crate) fn hidden_files<'f>(
        &self,
        files: impl Iterator<Item = MemberFile<'f>>,
    ) -> HashSet<FileId> {
        files
            .filter(|file| self.hides(file))
            .map(|file| file.id)
            .collect()
    }

    /// Whether a `report_hide` rule matches the file's path.
    fn path_is_hidden(&self, file: &MemberFile<'_>) -> bool {
        file.path
            .is_some_and(|path| self.exclusion.is_report_hidden(path, file.language))
    }

    /// [EXCLUSION-GENERATED-BANNER] Whether the file opens with a
    /// generator's banner.
    fn is_generated_output(&self, file_id: FileId) -> bool {
        self.analysed
            .get(&file_id)
            .is_some_and(|facts| facts.generated)
    }
}
