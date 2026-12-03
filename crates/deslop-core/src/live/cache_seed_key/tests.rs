//! Unit tests for [`super`] — [LIVE-CACHE-SEED-KEY].
//!
//! One case per component of the key, each mutating exactly that
//! component and requiring the seed to be refused. A cache seed is
//! served to the editor as an answer, so "accepted" here means "an
//! analysis run under these settings is allowed to speak for a session
//! running under those settings".

use std::path::Path;

use super::*;

/// The floor the reference key is built at.
const MIN_NODES: u32 = 8;

/// A different floor — a session that would cluster different subtrees.
const OTHER_MIN_NODES: u32 = 40;

/// A provider identity to vary against.
fn spec(model_version: &str) -> EmbeddingSpec {
    EmbeddingSpec {
        provider_id: "ollama".to_owned(),
        model_id: "nomic-embed-text".to_owned(),
        model_version: model_version.to_owned(),
        dimensions: 768,
    }
}

/// The reference key: `min_nodes = 8`, incremental, no config file,
/// embeddings off.
fn reference(root: &Path) -> CacheSeedKey {
    CacheSeedKey::new(root, MIN_NODES, true, None, EmbeddingMode::Off, &spec("1"))
}

/// Records `key` beside a fresh cache dir under `root`.
fn record(root: &Path, key: &CacheSeedKey) -> Result<(), std::io::Error> {
    std::fs::create_dir_all(crate::paths::cache_dir(root))?;
    write_seed_key(root, key);
    Ok(())
}

// The baseline: a run that recorded its own key accepts its own seed.
// Without this the refusals below would be satisfied by a predicate
// that refuses everything.
#[test]
fn a_run_accepts_the_seed_it_wrote_itself() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    record(temp.path(), &reference(temp.path()))?;
    assert!(
        seed_key_matches(temp.path(), &reference(temp.path())),
        "an unchanged run must warm-start from its own cache — refusing \
         every seed would make [LIVE-CACHE-SEED] pointless"
    );
    Ok(())
}

// No recorded key at all: a report of unknown provenance. This is also
// the upgrade path — every cache written before the key existed.
#[test]
fn a_seed_with_no_recorded_key_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    std::fs::create_dir_all(crate::paths::cache_dir(temp.path()))?;
    assert!(
        !seed_key_matches(temp.path(), &reference(temp.path())),
        "a cached report with no recorded provenance could have been \
         produced by any settings, including settings whose byte offsets \
         point somewhere else entirely"
    );
    Ok(())
}

/// A session key with the given components: the reference key
/// ([`reference`]) unless a component is named otherwise.
fn session_key(
    root: &Path,
    min_nodes: u32,
    incremental: bool,
    config: Option<&Path>,
    embeddings: EmbeddingMode,
    model_version: &str,
) -> CacheSeedKey {
    CacheSeedKey::new(
        root,
        min_nodes,
        incremental,
        config,
        embeddings,
        &spec(model_version),
    )
}

/// Path of the config file a case writes under `root`.
fn config_path(root: &Path) -> std::path::PathBuf {
    root.join(".deslop.toml")
}

/// A config file's contents that hide nothing.
const CONFIG_HIDING_NOTHING: &[u8] = b"[report]\nhide = []\n";
/// A config file's contents that hide `vendor/**`.
const CONFIG_HIDING_VENDOR: &[u8] = b"[report]\nhide = [\"vendor/**\"]\n";

/// One way a session's settings differ from the run that wrote its
/// seed: the run's key, what the session changes before asking for the
/// seed, the session's key after that change, and why the difference
/// must refuse the seed. Each case varies exactly one component of the
/// key — the component the comment names.
struct Refusal {
    /// The key of the run that wrote the seed, after any file its
    /// settings need is in place.
    recorded: fn(&Path) -> std::io::Result<CacheSeedKey>,
    /// A change outside the key itself — a file edited in place — made
    /// between recording and asking.
    change: Option<fn(&Path) -> std::io::Result<()>>,
    /// The asking session's key.
    other: fn(&Path) -> CacheSeedKey,
    /// Why a report under the recorded settings cannot answer for the
    /// session's.
    why: String,
}

/// Every single-component difference, each of which must refuse the seed.
fn refusals() -> Vec<Refusal> {
    vec![
        // `min_nodes` decides which subtrees are even candidates, so a
        // report computed at another floor is a different analysis.
        Refusal {
            recorded: |root| Ok(reference(root)),
            change: None,
            other: |root| session_key(root, OTHER_MIN_NODES, true, None, EmbeddingMode::Off, "1"),
            why: format!(
                "a report clustered at {MIN_NODES} nodes does not answer for a \
                 session running at {OTHER_MIN_NODES}"
            ),
        },
        // The incremental flag decides whether the fingerprint cache is
        // consulted, which decides what the pass measured.
        Refusal {
            recorded: |root| Ok(reference(root)),
            change: None,
            other: |root| session_key(root, MIN_NODES, false, None, EmbeddingMode::Off, "1"),
            why: "the incremental setting is part of what produced the report".to_owned(),
        },
        // Turning embeddings on adds a whole similarity axis: clusters
        // exist in the seeded report that this session would never have
        // found, and vice versa.
        Refusal {
            recorded: |root| Ok(reference(root)),
            change: None,
            other: |root| session_key(root, MIN_NODES, true, None, EmbeddingMode::Required, "1"),
            why: "an embeddings-off report carries no semantic axis; serving it to \
                  an embeddings-on session hides every Type-4 cluster the session \
                  exists to show"
                .to_owned(),
        },
        // Same mode, different model: the same axis measured by a
        // different instrument.
        Refusal {
            recorded: |root| {
                Ok(session_key(
                    root,
                    MIN_NODES,
                    true,
                    None,
                    EmbeddingMode::Required,
                    "1",
                ))
            },
            change: None,
            other: |root| session_key(root, MIN_NODES, true, None, EmbeddingMode::Required, "2"),
            why: "a re-pulled or re-versioned model produces different cosines, so \
                  it produces different clusters"
                .to_owned(),
        },
        // A config file that has been *edited* keeps its path, so the
        // path alone cannot detect it. The digest is what does.
        Refusal {
            recorded: |root| {
                std::fs::write(config_path(root), CONFIG_HIDING_NOTHING)?;
                Ok(session_key(
                    root,
                    MIN_NODES,
                    true,
                    Some(&config_path(root)),
                    EmbeddingMode::Off,
                    "1",
                ))
            },
            change: Some(|root| std::fs::write(config_path(root), CONFIG_HIDING_VENDOR)),
            other: |root| {
                session_key(
                    root,
                    MIN_NODES,
                    true,
                    Some(&config_path(root)),
                    EmbeddingMode::Off,
                    "1",
                )
            },
            why: "the config path did not change — only its contents did — so a \
                  path-only key would have served a report scoped to files the user \
                  has since excluded"
                .to_owned(),
        },
        // Adding a config file where there was none is the same class of
        // change as editing one.
        Refusal {
            recorded: |root| Ok(reference(root)),
            change: Some(|root| std::fs::write(config_path(root), CONFIG_HIDING_VENDOR)),
            other: |root| {
                session_key(
                    root,
                    MIN_NODES,
                    true,
                    Some(&config_path(root)),
                    EmbeddingMode::Off,
                    "1",
                )
            },
            why: "an unconfigured report does not answer for a configured session".to_owned(),
        },
    ]
}

// Every single-component difference refuses the seed, and the run that
// wrote it still accepts it — so each refusal is about the component
// that differs and nothing else.
#[test]
fn a_seed_from_a_session_differing_in_any_component_is_refused(
) -> Result<(), Box<dyn std::error::Error>> {
    for refusal in refusals() {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let recorded = (refusal.recorded)(root)?;
        record(root, &recorded)?;
        if let Some(change) = refusal.change {
            change(root)?;
        }
        let other = (refusal.other)(root);
        assert!(
            seed_key_matches(root, &recorded),
            "{} — yet the run that wrote the seed no longer accepts it",
            refusal.why
        );
        assert!(
            !seed_key_matches(root, &other),
            "{} — yet the seed was served: {:?} vs {:?}",
            refusal.why,
            recorded,
            other
        );
    }
    Ok(())
}

// The whole file, not a prefix: a key that differs only in its last
// component must be refused too.
#[test]
fn the_comparison_reads_the_whole_key_not_a_prefix() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    record(temp.path(), &reference(temp.path()))?;
    let truncated = crate::paths::cache_dir(temp.path()).join(SEED_KEY_FILE_NAME);
    let recorded = std::fs::read_to_string(&truncated)?;
    let head = recorded.lines().take(2).collect::<Vec<_>>().join("\n");
    std::fs::write(&truncated, head)?;
    assert!(
        !seed_key_matches(temp.path(), &reference(temp.path())),
        "a key file holding only the first two components describes only \
         the first two components: {recorded}"
    );
    Ok(())
}
