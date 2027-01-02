//! The noise-bank corpus each pin is judged through.

use super::*;

/// The member corpus: registered sources plus one whole-member
/// fingerprint apiece, mirroring the whole-filter harness the
/// polymorphic and dict-assert pins use.
pub(super) struct Corpus {
    registry: FileRegistry,
    sources: Vec<(FileId, &'static str)>,
    members: Vec<Fingerprint>,
    language: &'static str,
}

impl Corpus {
    pub(super) fn new(language: &'static str) -> Self {
        Self {
            registry: FileRegistry::new(),
            sources: Vec::new(),
            members: Vec::new(),
            language,
        }
    }

    /// Registers `source` and offers `byte_range` of it as one member.
    pub(super) fn member(mut self, source: &'static str, byte_range: ByteRange) -> Self {
        let file_id = self.registry.register(PathBuf::from(MEMBER_PATH));
        self.sources.push((file_id, source));
        self.members.push(Fingerprint {
            hash: [0_u8; 32],
            file_id,
            byte_range,
            node_count: MEMBER_NODES,
        });
        self
    }

    /// Runs the whole noise bank over the members.
    pub(super) fn verdict(self) -> Option<NoiseFilter> {
        let sources: HashMap<FileId, Vec<u8>> = self
            .sources
            .iter()
            .map(|(file_id, text)| (*file_id, text.as_bytes().to_vec()))
            .collect();
        let languages: HashMap<FileId, &'static str> = self
            .sources
            .iter()
            .map(|(file_id, _)| (*file_id, self.language))
            .collect();
        is_noise_pattern(&self.members, &sources, &languages, &ParseCache::new())
    }
}

impl Pin {
    /// The byte range `source` contributes as a member under `cut`.
    pub(super) fn member_range(&self, source: &'static str) -> ByteRange {
        assert!(
            source.contains(self.needle),
            "fixture needle {:?} must exist in the member source",
            self.needle
        );
        let start = source.find(self.needle).unwrap_or_default();
        match self.cut {
            // The file start through the end of the statement holding
            // the needle.
            Cut::Statement => ByteRange {
                start: 0,
                end: source.len().saturating_sub(1).max(start),
            },
            // The needle through the source's last closing parenthesis.
            Cut::Call => {
                assert!(
                    source.contains(')'),
                    "a closing parenthesis must exist in the member source"
                );
                let end = source
                    .rfind(')')
                    .map_or(source.len(), |close| close.saturating_add(1));
                ByteRange { start, end }
            }
            // The needle through the end of `close`.
            Cut::Expression(close) => {
                assert!(
                    source.contains(close),
                    "fixture close {close:?} must exist in the member source"
                );
                let end = source
                    .find(close)
                    .map_or(source.len(), |at| at.saturating_add(close.len()));
                ByteRange { start, end }
            }
        }
    }

    /// Builds both members and runs the whole noise bank over them.
    pub(super) fn verdict(&self) -> Option<NoiseFilter> {
        Corpus::new(self.language)
            .member(self.sources[0], self.member_range(self.sources[0]))
            .member(self.sources[1], self.member_range(self.sources[1]))
            .verdict()
    }
}
