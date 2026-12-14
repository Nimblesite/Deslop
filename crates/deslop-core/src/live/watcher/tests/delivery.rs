//! Source-event delivery stays complete and ordered ([LIVE-WATCHER-DELIVERY]).

mod directories;
mod removals;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use notify::{event::DataChange, Event, EventHandler, EventKind};
use tokio::sync::mpsc;

use super::super::{live_exclusion, own_outputs, WatcherHandler};
use crate::config::ExclusionConfig;

/// Burst deliberately exceeds a small watcher queue's capacity.
const BURST_SIZE: usize = 257;
/// First generated path index.
const FIRST_EVENT: usize = 0;
/// Supported language suffix for source changes.
const SOURCE_EXTENSION: &str = "rs";
/// Stable generated path prefix.
const SOURCE_PREFIX: &str = "source";
/// Repeated source edits remain separate across callbacks.
const FIRST_SOURCE: &str = "first.rs";
/// A second source makes arrival order distinguishable.
const SECOND_SOURCE: &str = "second.rs";
/// An explicit configuration override can have no supported extension.
const CONFIG_PATH: &str = "workspace-settings";
/// Ignore changes bypass the source filter.
const IGNORE_PATH: &str = ".gitignore";
/// Removed directories must reach descendant eviction without an extension.
const REMOVED_DIRECTORY: &str = "removed-directory";
/// The server's own output directory under the watch root.
const OUTPUT_DIR: &str = ".deslop";
/// Where the server writes its live cache files.
const CACHE_DIR: &str = "cache";
/// A temporary cache file renamed into place, so gone by the time it is seen.
const CACHE_TEMP: &str = "live-report.json.tmp";
/// A source-looking file under the output directory is still server output.
const OUTPUT_SOURCE: &str = "copied.rs";
/// The atomic-rename event a cache save raises.
const RENAME: EventKind = EventKind::Modify(notify::event::ModifyKind::Name(
    notify::event::RenameMode::Any,
));
/// The event raised when the cache directory is first created.
const FOLDER_CREATE: EventKind = EventKind::Create(notify::event::CreateKind::Folder);
/// Reusable change kind for direct admission checks.
const CONTENT_CHANGE: EventKind =
    EventKind::Modify(notify::event::ModifyKind::Data(DataChange::Content));
/// A definite directory removal must bypass source extension admission.
const DIRECTORY_REMOVAL: EventKind = EventKind::Remove(notify::event::RemoveKind::Folder);

/// Builds distinct source changes beyond the former bounded queue limit.
fn source_paths() -> Vec<PathBuf> {
    (FIRST_EVENT..BURST_SIZE)
        .map(|index| PathBuf::from(format!("{SOURCE_PREFIX}{index}.{SOURCE_EXTENSION}")))
        .collect()
}

/// Installs the actual watcher admission policy with an observable receiver.
fn handler(sender: mpsc::UnboundedSender<PathBuf>) -> WatcherHandler {
    WatcherHandler {
        root: PathBuf::from(directories::WATCH_ROOT),
        own_outputs: own_outputs(Path::new(directories::WATCH_ROOT)),
        sender,
        allowed: HashSet::from([SOURCE_EXTENSION.to_owned()]),
        exclusion: live_exclusion(Arc::new(ExclusionConfig::empty())),
        watched_config_paths: Vec::new(),
    }
}

/// Builds a real notify content-change event with the supplied ordered paths.
fn source_event(paths: &[PathBuf]) -> Event {
    paths
        .iter()
        .fold(Event::new(CONTENT_CHANGE), |event, path| {
            event.add_path(path.clone())
        })
}

/// Every expected source edit must arrive, in the original order.
fn assert_delivered(received: &[PathBuf], expected: &[PathBuf]) {
    assert_eq!(
        received.first(),
        expected.first(),
        "the first source edit must arrive"
    );
    assert_eq!(
        received.len(),
        expected.len(),
        "a full watcher queue must not discard source edits"
    );
    assert_eq!(
        received, expected,
        "every changed source path must reach the scheduler in order"
    );
}

/// Drains only paths the real callback already delivered, without waiting.
fn drain(receiver: &mut mpsc::UnboundedReceiver<PathBuf>) -> Vec<PathBuf> {
    std::iter::from_fn(|| receiver.try_recv().ok()).collect()
}

#[test]
fn source_burst_preserves_every_changed_path() {
    let expected = source_paths();
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut watcher = handler(sender);
    watcher.handle_event(Ok(source_event(&expected)));
    let delivered = drain(&mut receiver);
    assert_delivered(&delivered, &expected);
}

#[test]
fn callback_deduplication_preserves_later_edits_to_the_same_source() {
    let first = PathBuf::from(FIRST_SOURCE);
    let second = PathBuf::from(SECOND_SOURCE);
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut watcher = handler(sender);
    watcher.handle_event(Ok(source_event(&[
        first.clone(),
        first.clone(),
        second.clone(),
    ])));
    watcher.handle_event(Ok(source_event(std::slice::from_ref(&first))));
    assert_delivered(&drain(&mut receiver), &[first.clone(), second, first]);
}

#[test]
fn admitted_event_classes_drain_in_order_after_sender_closes() {
    let expected = [CONFIG_PATH, IGNORE_PATH, REMOVED_DIRECTORY, FIRST_SOURCE].map(PathBuf::from);
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut watcher = handler(sender);
    watcher
        .watched_config_paths
        .push(PathBuf::from(CONFIG_PATH));
    watcher.forward_one(PathBuf::from(CONFIG_PATH), CONTENT_CHANGE);
    watcher.forward_one(PathBuf::from(IGNORE_PATH), CONTENT_CHANGE);
    watcher.forward_one(PathBuf::from(REMOVED_DIRECTORY), DIRECTORY_REMOVAL);
    watcher.forward_one(PathBuf::from(FIRST_SOURCE), CONTENT_CHANGE);
    drop(watcher);
    assert_delivered(&drain(&mut receiver), &expected);
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::error::TryRecvError::Disconnected)
    ));
}

#[test]
fn closed_receiver_allows_callbacks_to_finish() {
    let (sender, receiver) = mpsc::unbounded_channel();
    let mut watcher = handler(sender);
    drop(receiver);
    watcher.handle_event(Ok(source_event(&source_paths())));
    assert!(watcher.sender.is_closed());
}

#[test]
fn the_servers_own_cache_writes_never_start_a_pass() {
    let root = PathBuf::from(directories::WATCH_ROOT);
    let output = root.join(OUTPUT_DIR);
    let cache = output.join(CACHE_DIR);
    let source = root.join(FIRST_SOURCE);
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let watcher = handler(sender);
    for (path, kind) in [
        (output.clone(), FOLDER_CREATE),
        (cache.clone(), FOLDER_CREATE),
        (cache.join(CACHE_TEMP), RENAME),
        (cache.join(CACHE_TEMP), DIRECTORY_REMOVAL),
        (output.join(OUTPUT_SOURCE), CONTENT_CHANGE),
        (cache, DIRECTORY_REMOVAL),
        (source.clone(), CONTENT_CHANGE),
    ] {
        watcher.forward_one(path, kind);
    }
    assert_delivered(&drain(&mut receiver), &[source]);
}
