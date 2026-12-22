//! Structural events retain complete subtrees ([LIVE-WATCHER-DIRECTORIES]).

use std::{path::PathBuf, sync::Arc};

use notify::{
    event::{CreateKind, Flag, ModifyKind, RenameMode},
    Event, EventHandler, EventKind,
};
use tokio::sync::mpsc;

use super::{assert_delivered, drain, handler, source_event, FIRST_SOURCE};
use crate::{config::ExclusionConfig, live::watcher::WatcherHandler};

/// Directory newly created or moved into the workspace.
const CREATED: &str = "created";
/// A removed rename source has no surviving metadata.
const PREVIOUS: &str = "previous";
/// Built-in exclusions must stop subtree traversal before it starts.
const EXCLUDED: &str = "node_modules";
/// A regular build file must not trigger directory discovery.
const BUILD_FILE: &str = "compiled.tmp";
/// The fixture watch root used by the common callback handler.
pub(super) const WATCH_ROOT: &str = "workspace";
/// Every rename classification must preserve structural changes.
const RENAME_MODES: &[RenameMode] = &[
    RenameMode::From,
    RenameMode::To,
    RenameMode::Both,
    RenameMode::Any,
    RenameMode::Other,
];
/// Builds the three create event kinds (specific, `Any`, `Other`).
const fn create_kinds(primary: CreateKind) -> [EventKind; 3] {
    [
        EventKind::Create(primary),
        EventKind::Create(CreateKind::Any),
        EventKind::Create(CreateKind::Other),
    ]
}
/// Creation kinds that must all discover a new directory's sources.
const FOLDER_CREATE_KINDS: [EventKind; 3] = create_kinds(CreateKind::Folder);
/// Creation kinds that must all keep a new source file.
const FILE_CREATE_KINDS: [EventKind; 3] = create_kinds(CreateKind::File);
/// Root and receiver keep callback tests independent of OS event timing.
type DirectoryFixture = (
    tempfile::TempDir,
    WatcherHandler,
    mpsc::UnboundedReceiver<PathBuf>,
);

fn directory_fixture() -> std::io::Result<DirectoryFixture> {
    let root = tempfile::tempdir()?;
    std::fs::create_dir(root.path().join(CREATED))?;
    std::fs::create_dir(root.path().join(EXCLUDED))?;
    std::fs::write(root.path().join(BUILD_FILE), [])?;
    std::fs::write(root.path().join(FIRST_SOURCE), [])?;
    let (sender, receiver) = mpsc::unbounded_channel();
    let mut watcher = handler(sender);
    let exclusion = ExclusionConfig::empty().with_scan_root(root.path());
    watcher.exclusion = super::super::super::live_exclusion(Arc::new(exclusion));
    Ok((root, watcher, receiver))
}

/// Feeds one event per kind in `kinds` over `paths` and requires each to
/// deliver exactly `expected`.
fn assert_each_kind_delivers(
    watcher: &mut WatcherHandler,
    receiver: &mut mpsc::UnboundedReceiver<PathBuf>,
    kinds: impl IntoIterator<Item = EventKind>,
    paths: &[PathBuf],
    expected: &[PathBuf],
) {
    for kind in kinds {
        watcher.handle_event(Ok(source_event(paths).set_kind(kind)));
        assert_delivered(&drain(receiver), expected);
    }
}

/// The rename event of one classification.
fn rename_kind(mode: RenameMode) -> EventKind {
    EventKind::Modify(ModifyKind::Name(mode))
}

/// Requires every rename classification over `paths` to deliver exactly
/// `paths`.
fn assert_every_rename_delivers(
    watcher: &mut WatcherHandler,
    receiver: &mut mpsc::UnboundedReceiver<PathBuf>,
    paths: &[PathBuf],
) {
    assert_each_kind_delivers(
        watcher,
        receiver,
        RENAME_MODES.iter().copied().map(rename_kind),
        paths,
        paths,
    );
}

/// Verifies creation `kinds` deliver `kept` while dropping `dropped`.
fn assert_create_keeps_only(
    kinds: [EventKind; 3],
    kept: &str,
    dropped: &str,
) -> std::io::Result<()> {
    let (root, mut watcher, mut receiver) = directory_fixture()?;
    let keep_path = root.path().join(kept);
    let paths = [keep_path.clone(), root.path().join(dropped)];
    assert_each_kind_delivers(
        &mut watcher,
        &mut receiver,
        kinds,
        &paths,
        std::slice::from_ref(&keep_path),
    );
    Ok(())
}

#[test]
fn directory_creation_keeps_sources_and_rejects_excluded_build_output() -> std::io::Result<()> {
    assert_create_keeps_only(FOLDER_CREATE_KINDS, CREATED, EXCLUDED)
}

#[test]
fn rename_events_keep_missing_old_directories_and_existing_new_directories() -> std::io::Result<()>
{
    let (root, mut watcher, mut receiver) = directory_fixture()?;
    let expected = [root.path().join(PREVIOUS), root.path().join(CREATED)];
    assert_every_rename_delivers(&mut watcher, &mut receiver, &expected);
    Ok(())
}

#[test]
fn rename_source_eviction_survives_exclusions_but_new_excluded_targets_do_not(
) -> std::io::Result<()> {
    let (root, mut watcher, mut receiver) = directory_fixture()?;
    let paths = [root.path().join(CREATED), root.path().join(EXCLUDED)];
    let evicting = RENAME_MODES
        .iter()
        .copied()
        .filter(|mode| *mode != RenameMode::To)
        .map(rename_kind);
    assert_each_kind_delivers(&mut watcher, &mut receiver, evicting, &paths, &paths);
    let arriving = std::iter::once(RenameMode::To).map(rename_kind);
    assert_each_kind_delivers(
        &mut watcher,
        &mut receiver,
        arriving,
        &paths,
        &[root.path().join(CREATED)],
    );
    Ok(())
}

#[test]
fn file_creations_keep_sources_without_discovering_regular_build_files() -> std::io::Result<()> {
    assert_create_keeps_only(FILE_CREATE_KINDS, FIRST_SOURCE, BUILD_FILE)
}

#[test]
fn rename_events_skip_regular_build_files_and_keep_source_or_structural_paths(
) -> std::io::Result<()> {
    let (root, mut watcher, mut receiver) = directory_fixture()?;
    let expected = [PREVIOUS, CREATED, FIRST_SOURCE].map(|name| root.path().join(name));
    let paths = [expected.to_vec(), vec![root.path().join(BUILD_FILE)]].concat();
    assert_each_kind_delivers(
        &mut watcher,
        &mut receiver,
        RENAME_MODES.iter().copied().map(rename_kind),
        &paths,
        &expected,
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn rename_events_keep_leaf_and_directory_symlink_aliases() -> std::io::Result<()> {
    const FILE_ALIAS: &str = "source-link.tmp";
    const DIRECTORY_ALIAS: &str = "directory-link.tmp";
    let (root, mut watcher, mut receiver) = directory_fixture()?;
    let expected = [FILE_ALIAS, DIRECTORY_ALIAS].map(|name| root.path().join(name));
    for (target, alias) in [(FIRST_SOURCE, FILE_ALIAS), (CREATED, DIRECTORY_ALIAS)] {
        std::os::unix::fs::symlink(root.path().join(target), root.path().join(alias))?;
    }
    assert_every_rename_delivers(&mut watcher, &mut receiver, &expected);
    Ok(())
}

/// A kernel overflow contains no individual paths ([LIVE-WATCHER-RESCAN]).
#[test]
fn rescan_without_paths_preserves_the_workspace_reconciliation_request() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut watcher = handler(sender);
    watcher.handle_event(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
    assert_delivered(&drain(&mut receiver), &[PathBuf::from(WATCH_ROOT)]);
}
