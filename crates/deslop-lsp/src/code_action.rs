//! `textDocument/codeAction` surface ([AUTOFIX-EXTRACT-CODE-ACTION]).
//!
//! Thin projection layer: clusters intersecting the requested range
//! come from the lock-free report snapshot, the refactor plan comes
//! from `deslop-core::refactor`, and this module only maps byte-based
//! [`PlannedEdit`]s onto LSP positions. No AST walking, no code
//! emission here ([AUTOFIX-EXTRACT-CODE-ACTION] layering rule).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use deslop_core::{
    live::report_for_range_in,
    refactor::{
        self,
        consolidate::{compute_consolidation_plan, ConsolidationOutcome},
        ExtractMethodPlan,
    },
    report::{Report, ReportCluster},
    OpenBuffers,
};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, MessageType, Range, TextEdit, Uri,
    WorkspaceEdit,
};

use crate::{
    client::Client,
    position::{byte_for_position, position_for_byte},
};

/// User-facing action title, verbatim per [AUTOFIX-EXTRACT-NORTH-STAR].
pub const EXTRACT_ACTION_TITLE: &str = "Extract identical code to shared method";

/// User-facing title of the mechanical merge action
/// ([AUTOFIX-MERGE-CODE-ACTION]).
pub const MERGE_ACTION_TITLE: &str = "Merge duplicates into one parameterised helper";

/// User-facing title of the cross-file consolidation action
/// ([AUTOFIX-CONSOLIDATE-SURFACE]).
pub const CONSOLIDATE_ACTION_TITLE: &str =
    "Consolidate identical duplicates into one canonical definition";

/// Inputs needed to compute `textDocument/codeAction` offers for one range.
#[derive(Debug)]
pub struct CodeActionInput<'a> {
    /// Lock-free snapshot of the current report.
    pub report: &'a Report,
    /// Workspace root for resolving relative occurrence paths.
    pub workspace_root: &'a Path,
    /// Lock-free snapshot of the buffers the report analysed.
    pub buffers: &'a OpenBuffers,
    /// Absolute path of the requested document.
    pub path: &'a Path,
    /// LSP URI of the requested document.
    pub uri: &'a Uri,
    /// Analysed UTF-8 source bytes of the requested document.
    pub source: &'a [u8],
    /// Requested editor selection range.
    pub range: Range,
}

/// Builds the `refactor.extract` and `refactor.rewrite` actions for every
/// eligible cluster intersecting `input.range` — one complete,
/// atomically-applicable `WorkspaceEdit` per extract action, and rewrite
/// offers only when preconditions admit a mechanical plan
/// ([AUTOFIX-EXTRACT-CODE-ACTION], [AUTOFIX-CONSOLIDATE-SURFACE]).
#[must_use]
pub fn build_for_range(input: &CodeActionInput<'_>) -> Vec<CodeActionOrCommand> {
    let Ok(text) = std::str::from_utf8(input.source) else {
        return Vec::new();
    };
    let start_byte = byte_for_position(text, input.range.start);
    let end_byte = byte_for_position(text, input.range.end);
    let mut actions = Vec::new();
    for cluster in &report_for_range_in(
        input.report,
        input.workspace_root,
        input.path,
        start_byte,
        end_byte,
    ) {
        let Some(parser) = cluster
            .occurrences
            .first()
            .and_then(refactor::parser_for_occurrence)
        else {
            continue;
        };
        if let Some(plan) = plan_for_cluster(cluster, input.source, parser.as_ref()) {
            actions.push(action_for_plan(input.uri, text, &plan));
        } else if refactor::preconditions::eligible_ranges(cluster).is_some() {
            actions.push(rewrite_offer(cluster, MERGE_ACTION_TITLE));
        } else if can_consolidate(
            cluster,
            input.workspace_root,
            input.buffers,
            parser.as_ref(),
        ) {
            actions.push(rewrite_offer(cluster, CONSOLIDATE_ACTION_TITLE));
        }
    }
    actions
}

/// True only when the consolidation planner admits a mechanical edit for
/// `cluster`, preventing impossible offers from appearing in the editor menu
/// ([AUTOFIX-CONSOLIDATE-SURFACE]).
fn can_consolidate(
    cluster: &ReportCluster,
    workspace_root: &Path,
    buffers: &OpenBuffers,
    parser: &dyn deslop_core::lang::LanguageParser,
) -> bool {
    if !refactor::preconditions::consolidation_candidate(cluster) {
        return false;
    }
    let Some(sources) = consolidation_sources(cluster, workspace_root, buffers) else {
        return false;
    };
    matches!(
        compute_consolidation_plan(cluster, &sources, parser),
        Ok(ConsolidationOutcome::Mechanical(_))
    )
}

/// Reads the analysed bytes for every visible occurrence file in `cluster`.
fn consolidation_sources(
    cluster: &ReportCluster,
    workspace_root: &Path,
    buffers: &OpenBuffers,
) -> Option<HashMap<PathBuf, Vec<u8>>> {
    let mut sources = HashMap::new();
    for occurrence in cluster.occurrences.iter().filter(|entry| !entry.hidden) {
        if sources.contains_key(&occurrence.path) {
            continue;
        }
        let source = buffers.read(&workspace_root.join(&occurrence.path)).ok()?;
        let _inserted = sources.insert(occurrence.path.clone(), source.bytes);
    }
    Some(sources)
}

/// The lazily-resolved `refactor.rewrite` offer shared by the merge
/// and consolidation actions ([AUTOFIX-MERGE-CODE-ACTION] step 1,
/// [AUTOFIX-CONSOLIDATE-SURFACE]): the edit is omitted and `data`
/// carries the cluster id for `codeAction/resolve`, where the engine
/// routes by cluster shape.
fn rewrite_offer(cluster: &deslop_core::report::ReportCluster, title: &str) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: title.to_owned(),
        kind: Some(CodeActionKind::REFACTOR_REWRITE),
        is_preferred: Some(true),
        data: Some(serde_json::json!({ "cluster_id": cluster.id })),
        ..CodeAction::default()
    })
}

/// The cluster id stashed in a rewrite offer's `data`, if any.
#[must_use]
pub fn offered_cluster_id(action: &CodeAction) -> Option<String> {
    action
        .data
        .as_ref()
        .and_then(|data| data.pointer("/cluster_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// Finishes a rewrite offer with the computed plan
/// ([AUTOFIX-MERGE-CODE-ACTION] step 2): mechanical plans attach the
/// transactional `WorkspaceEdit`; refusals disable the action with the
/// routing reason so the user sees why.
#[must_use]
pub fn resolved_action(
    mut action: CodeAction,
    plan: &deslop_core::wire_generated::MergePlan,
) -> CodeAction {
    match &plan.verdict {
        deslop_core::wire_generated::MergeVerdict::Mechanical => {
            let edit = plan
                .workspace_edit
                .clone()
                .and_then(|value| serde_json::from_value::<WorkspaceEdit>(value).ok());
            match edit {
                // An enabled action without an edit would apply as a
                // silent no-op, so a missing/malformed edit disables.
                Some(edit) => action.edit = Some(edit),
                None => {
                    action.disabled = Some(lsp_types::CodeActionDisabled {
                        reason: "the engine returned no applicable edit for this plan".to_owned(),
                    });
                }
            }
        }
        deslop_core::wire_generated::MergeVerdict::AiOrHuman { reason } => {
            action.disabled = Some(lsp_types::CodeActionDisabled {
                reason: reason.clone(),
            });
        }
    }
    action
}

/// Announces a refusal attached at resolve time as a visible warning.
///
/// VS Code honours `disabled` only on the `textDocument/codeAction`
/// response; a `disabled` field attached during `codeAction/resolve` is
/// ignored, so without this message the user's click is a silent no-op.
/// The `window/showMessage` warning carries the refusal reason instead
/// (, [AUTOFIX-MERGE-CODE-ACTION]).
pub async fn warn_if_refused(client: &Client, action: CodeAction) -> CodeAction {
    if let Some(disabled) = &action.disabled {
        let text = format!("Deslop can't apply '{}': {}", action.title, disabled.reason);
        client.show_message(MessageType::WARNING, text).await;
    }
    action
}

/// Computes one cluster's plan, logging (rather than surfacing) parse
/// failures so a single unreadable file cannot break the whole
/// code-action response.
fn plan_for_cluster(
    cluster: &deslop_core::report::ReportCluster,
    source: &[u8],
    parser: &dyn deslop_core::lang::LanguageParser,
) -> Option<ExtractMethodPlan> {
    match refactor::compute_plan(cluster, source, parser) {
        Ok(plan) => plan,
        Err(error) => {
            tracing::warn!(cluster_id = %cluster.id, %error, "extract plan computation failed");
            None
        }
    }
}

/// Maps a byte-addressed plan onto one LSP `CodeAction` with a
/// same-document `WorkspaceEdit` ([AUTOFIX-EXTRACT-WORKSPACE-EDIT]).
fn action_for_plan(uri: &Uri, text: &str, plan: &ExtractMethodPlan) -> CodeActionOrCommand {
    let edits: Vec<TextEdit> = plan
        .edits
        .iter()
        .map(|edit| TextEdit {
            range: Range {
                start: position_for_byte(text, edit.start_byte),
                end: position_for_byte(text, edit.end_byte),
            },
            new_text: edit.new_text.clone(),
        })
        .collect();
    CodeActionOrCommand::CodeAction(CodeAction {
        title: EXTRACT_ACTION_TITLE.to_owned(),
        kind: Some(CodeActionKind::REFACTOR_EXTRACT),
        edit: Some(WorkspaceEdit {
            changes: Some(HashMap::from([(uri.clone(), edits)])),
            ..WorkspaceEdit::default()
        }),
        ..CodeAction::default()
    })
}

#[cfg(test)]
#[allow(clippy::missing_docs_in_private_items)]
#[path = "code_action_tests.rs"]
mod tests;
