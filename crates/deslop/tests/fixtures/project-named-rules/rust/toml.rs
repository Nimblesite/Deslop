use crate::lang::{Grammar, LanguageParser, Tree};

pub struct Toml;

impl LanguageParser for Toml {
    fn id(&self) -> &'static str {
        "toml"
    }

    fn file_extensions(&self) -> &'static [&'static str] {
        &["toml", "yml"]
    }

    fn grammar(&self) -> Grammar {
        Grammar::load("toml").with_injections(&["json"]).strict(true)
    }

    fn parse_and_normalize(&self, source: &str) -> Option<Tree> {
        let trimmed = source.trim_start_matches('\u{feff}');
        let tree = self.grammar().parse(trimmed)?;
        let normalized = tree.strip_trivia().fold_scalars();
        normalized.validate().ok()?;
        Some(normalized)
    }
}
