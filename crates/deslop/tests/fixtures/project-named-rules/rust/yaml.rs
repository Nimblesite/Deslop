use crate::lang::{Grammar, LanguageParser, Tree};

pub struct Yaml;

impl LanguageParser for Yaml {
    fn id(&self) -> &'static str {
        "yaml"
    }

    fn file_extensions(&self) -> &'static [&'static str] {
        &["yaml", "yml"]
    }

    fn grammar(&self) -> Grammar {
        Grammar::load("yaml").with_injections(&["json"]).strict(true)
    }

    fn parse_and_normalize(&self, source: &str) -> Option<Tree> {
        let trimmed = source.trim_start_matches('\u{feff}');
        let tree = self.grammar().parse(trimmed)?;
        let normalized = tree.strip_trivia().fold_scalars();
        normalized.validate().ok()?;
        Some(normalized)
    }
}
