//! [FUSED-CONTENT-GATE-CALL-TARGET] Member-call selectors name behavior, not local variables.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    hash::BuildHasher,
};

use super::{
    frontier::{frontiers_aligned, leaf_bytes, population, MemberContent, Population},
    rename::Corroboration,
};
use crate::fingerprint::{subtree_hash, HashScratch};
use crate::{
    ast::{ByteRange, NormalizedNode},
    lang::shared::IDENTIFIER_KIND,
    state::FileId,
};

mod contracts;
mod sites;

/// The prefix or suffix carried by a sync/async twin's external call selector.
const ASYNC_AFFIX: &[u8] = b"Async";

/// A changed external call is either a bounded async edit or a changed operation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CallTargetChange {
    /// The changed selector adds or removes only an async prefix or suffix.
    AsyncEdit,
    /// An unrelated external operation replaced the original.
    Other,
}

/// A callable name and its following parameter node.
const DECLARATION_NEIGHBORS: usize = 2;
/// Callable declarations whose names can be renamed together with copied callers.
const CALLABLE_DECLARATIONS: &[&str] = &[
    "method_definition",
    "method_declaration",
    "function_definition",
    "function_declaration",
    "function_item",
    "function_signature",
    "function_declaration_left",
    "method_or_prop_defn",
];

/// An external selector and the collaborator it is selected on.
pub(super) struct CallTarget {
    /// Sparse call metadata stays off the every-leaf frontier storage.
    site: Box<CallSite>,
}

/// Receiver ownership and call shape for one external selector.
struct CallSite {
    /// Frontier positions of the receiver handle and its AST-owned named contract.
    receivers: Vec<usize>,
    /// An explicit contract must survive slicing before it can prove a contradiction.
    contract: Option<usize>,
    /// Normalized call shape, independent of surrounding imports and declarations.
    shape: Option<[u8; blake3::OUT_LEN]>,
}

/// AST ownership before converting receiver byte ranges into frontier positions.
struct ReceiverSite<'node> {
    /// Handle and selector-naming contract ranges qualifying the selected operation.
    receivers: Vec<ByteRange>,
    /// The AST-selected contract whose ownership is stronger than a handle name.
    contract: Option<ByteRange>,
    /// The call is measured only when this region contains an owned receiver contract.
    call: &'node NormalizedNode,
}

impl CallTarget {
    /// One sparse descriptor, allocated only for an actual external selector.
    fn new(
        receivers: Vec<usize>,
        contract: Option<usize>,
        shape: Option<[u8; blake3::OUT_LEN]>,
    ) -> Self {
        Self {
            site: Box::new(CallSite {
                receivers,
                contract,
                shape,
            }),
        }
    }

    /// Frontier positions that can corroborate this receiver's rename.
    fn receiver_positions(&self) -> &[usize] {
        &self.site.receivers
    }

    /// Every name qualifying this call, with its contract last even when that
    /// contract does not name the selector and so cannot excuse its change.
    fn qualifier_positions(&self) -> Vec<usize> {
        let handles = self.site.receivers.iter().copied();
        handles
            .filter(|position| Some(*position) != self.site.contract)
            .chain(self.site.contract)
            .collect()
    }

    /// An AST-owned contract remains inside this matched region.
    fn has_contract(&self) -> bool {
        self.site.contract.is_some()
    }

    /// This call's normalized structural identity.
    fn shape(&self) -> Option<&[u8; blake3::OUT_LEN]> {
        self.site.shape.as_ref()
    }

    /// The same target inside a frontier that begins `offset` positions
    /// later — how a span's targets join a concatenated core
    /// ([FUSED-SHARED-SUBTREE-CORE]).
    pub(super) fn shifted(&self, offset: usize) -> Self {
        Self::new(
            self.receiver_positions()
                .iter()
                .map(|position| position.saturating_add(offset))
                .collect(),
            self.site
                .contract
                .map(|position| position.saturating_add(offset)),
            self.site.shape,
        )
    }

    /// The same target inside the stretch of `len` positions starting
    /// at `first`; a receiver outside the stretch no longer qualifies
    /// the selector ([FUSED-SHARED-SUBTREE-CORE]).
    pub(super) fn within(&self, first: usize, len: usize) -> Self {
        Self::new(
            self.receiver_positions()
                .iter()
                .filter_map(|position| position_within(*position, first, len))
                .collect(),
            self.site
                .contract
                .and_then(|position| position_within(position, first, len)),
            self.site.shape,
        )
    }
}

/// Marks frontier leaves that select methods declared outside the matched region.
pub(super) fn external_targets(
    root: &NormalizedNode,
    range: ByteRange,
    source: &[u8],
    leaves: &[ByteRange],
) -> Vec<Option<CallTarget>> {
    let nodes = covered_nodes(root, range);
    let declarations = declared_names(&nodes, source);
    let targets = external_selector_ranges(root, &nodes, &declarations, source);
    let needs_shapes = targets.values().any(|site| site.contract.is_some());
    leaves
        .iter()
        .map(|leaf| {
            targets
                .get(&(leaf.start, leaf.end))
                .map(|site| target_for_receiver(site, leaves, needs_shapes))
        })
        .collect()
}

/// Locates a call's receiver in the same collapsed frontier as its selector.
fn target_for_receiver(
    site: &ReceiverSite<'_>,
    leaves: &[ByteRange],
    needs_shapes: bool,
) -> CallTarget {
    CallTarget::new(
        site.receivers
            .iter()
            .filter_map(|range| leaves.iter().position(|leaf| leaf == range))
            .collect(),
        site.contract
            .and_then(|range| leaves.iter().position(|leaf| *leaf == range)),
        needs_shapes.then(|| subtree_hash(site.call, &mut HashScratch::default())),
    )
}

/// The same range mapping applies to handle and contract ownership.
fn position_within(position: usize, first: usize, len: usize) -> Option<usize> {
    position
        .checked_sub(first)
        .filter(|position| *position < len)
}

/// Selector spans whose names are not declared in the matched region.
fn external_selector_ranges<'node>(
    root: &'node NormalizedNode,
    nodes: &[&'node NormalizedNode],
    declarations: &BTreeSet<&[u8]>,
    source: &[u8],
) -> BTreeMap<(usize, usize), ReceiverSite<'node>> {
    let contracts = contracts::ReceiverContracts::new(root, nodes, source);
    nodes
        .iter()
        .filter_map(|node| external_call_target(node, &contracts, declarations, source))
        .collect()
}

/// A copied collaborator can rename the operation selected on it.
fn external_call_target<'node>(
    call: &'node NormalizedNode,
    contracts: &contracts::ReceiverContracts<'_, '_>,
    declarations: &BTreeSet<&[u8]>,
    source: &[u8],
) -> Option<((usize, usize), ReceiverSite<'node>)> {
    let selector = call_selector(call)?.byte_range;
    let name = source.get(selector.start..selector.end)?;
    if declarations.contains(name) {
        return None;
    }
    Some((
        (selector.start, selector.end),
        receiver_site(call, contracts),
    ))
}

/// Read the call's own shape and the AST-owned names that qualify its selector.
fn receiver_site<'node>(
    call: &'node NormalizedNode,
    contracts: &contracts::ReceiverContracts<'_, '_>,
) -> ReceiverSite<'node> {
    let contract = contracts::receiver_contract(call, contracts);
    let named_contract = contract.filter(|contract| {
        call_selector(call)
            .is_some_and(|selector| contracts::names_selector(*contract, selector, contracts))
    });
    let receivers = call_receiver(call)
        .map(|node| node.byte_range)
        .into_iter()
        .chain(named_contract)
        .collect();
    ReceiverSite {
        receivers,
        contract,
        call,
    }
}

/// [FUSED-CONTENT-GATE-CALL-TARGET] Whether the two members select
/// different behaviour through the calls they make outside the matched
/// region.
///
/// A method declared elsewhere is a fixed name. The copy did not author
/// it and cannot rename it at will, so `toHaveText` standing where its
/// partner says `toContainText` is a changed operation, not a copy, and
/// it contradicts the pair's content.
///
/// [`selector_renames`] excuses a changed selector when its receiver
/// renamed too. An exact `Async` prefix or suffix edit remains a measured Type-3
/// edit; it is neither a free rename nor an unrelated-operation veto
/// ([CLONE-BUCKETS-NORTH-STAR], [ACCURACY-RECOVERY-TWIN-FN]).
///
/// Renames read aligned frontier positions, including owned receiver
/// contracts ([FUSED-CONTENT-GATE-CALL-TARGET-CONTRACT]). An equal ordered
/// sequence of call shapes can also prove an unchanged receiver's operation
/// changed despite surrounding syntax ([FUSED-CONTENT-GATE-CALL-TARGET-PADDING]).
/// Other near-miss pairs retain their aligned-core verdict ([FUSED-SHARED-SUBTREE-CORE]).
///
/// Pinned by `type2_rename_call_targets`,
/// `js_literal_variation_calls::member_targets` and
/// `cluster_extent_statement_runs`.
pub(super) fn changed<S: BuildHasher>(
    left: &MemberContent,
    right: &MemberContent,
    sources: &HashMap<FileId, Vec<u8>, S>,
) -> Option<CallTargetChange> {
    let changed = changed_positions(left, right);
    if changed.is_empty() {
        return None;
    }
    if changed
        .iter()
        .all(|indices| async_affix_edit(left, right, *indices, sources))
    {
        Some(CallTargetChange::AsyncEdit)
    } else {
        Some(CallTargetChange::Other)
    }
}

/// Match authored positions, or independently corresponding call sites when the surrounding syntax differs.
fn changed_positions(left: &MemberContent, right: &MemberContent) -> Vec<(usize, usize)> {
    if frontiers_aligned(left, right) {
        unexcused_positions(left, right)
            .into_iter()
            .map(|index| (index, index))
            .collect()
    } else {
        sites::changes(left, right)
    }
}

/// Positions whose changed selectors have no corroborated receiver rename.
fn unexcused_positions(left: &MemberContent, right: &MemberContent) -> Vec<usize> {
    if !frontiers_aligned(left, right) {
        return Vec::new();
    }
    let corroboration =
        Corroboration::over(&population(&left.keys, &right.keys, Population::Identifier));
    left.keys
        .iter()
        .zip(&right.keys)
        .zip(left.external_calls.iter().zip(&right.external_calls))
        .enumerate()
        .filter_map(|(index, (keys, targets))| {
            unexcused_selector((left, right), keys, targets, &corroboration).then_some(index)
        })
        .collect()
}

/// Whether one changed external selector lacks a corroborated receiver rename.
fn unexcused_selector(
    members: (&MemberContent, &MemberContent),
    keys: (&super::frontier::LeafKey, &super::frontier::LeafKey),
    targets: (&Option<CallTarget>, &Option<CallTarget>),
    corroboration: &Corroboration,
) -> bool {
    keys.0.key != keys.1.key
        && targets
            .0
            .as_ref()
            .zip(targets.1.as_ref())
            .is_some_and(|targets| !selector_renames(members.0, members.1, targets, corroboration))
}

/// An external selector changed by exactly the conventional async affix.
fn async_affix_edit<S: BuildHasher>(
    left: &MemberContent,
    right: &MemberContent,
    indices: (usize, usize),
    sources: &HashMap<FileId, Vec<u8>, S>,
) -> bool {
    let Some((left_name, right_name)) =
        leaf_bytes(left, indices.0, sources).zip(leaf_bytes(right, indices.1, sources))
    else {
        return false;
    };
    has_async_affix(left_name, right_name) || has_async_affix(right_name, left_name)
}

/// A selector with one leading or trailing `Async`, and no other edit.
fn has_async_affix(longer: &[u8], shorter: &[u8]) -> bool {
    longer.strip_prefix(ASYNC_AFFIX) == Some(shorter)
        || longer.strip_suffix(ASYNC_AFFIX) == Some(shorter)
}

/// Whether a changed external selector is a rename rather than a
/// changed operation: the **receiver it is selected on** must itself be
/// a corroborated rename — the same handle or property mapped the same
/// way more than once, inside a mapping nothing contradicts
/// ([TECH-PMATCH-BAKER]) — at the same frontier position in both
/// members.
///
/// An operation swapped on the *same* collaborator changed what the code
/// does: `client.startJob` against `client.cancelJob` renames nothing
/// else and starts what it used to cancel. An operation carried to a
/// renamed collaborator is that collaborator's own vocabulary coming
/// with it: `ledger.postEntry` against `journal.writeRecord`, in a
/// function whose receiver, parameters, locals and types all rename
/// together, is one function written twice.
///
/// A call made on something that is not a name at all —
/// `expect(page.locator(..)).toHaveText(..)` — has no receiver to
/// corroborate and is never excused.
fn selector_renames(
    left: &MemberContent,
    right: &MemberContent,
    targets: (&CallTarget, &CallTarget),
    corroboration: &Corroboration,
) -> bool {
    targets.0.receiver_positions().iter().any(|index| {
        targets.1.receiver_positions().contains(index)
            && left
                .keys
                .get(*index)
                .zip(right.keys.get(*index))
                .is_some_and(|(left, right)| corroboration.admits((left.key, right.key)))
    })
}

/// Nodes wholly covered by the reported bytes; enclosing callback headers never enter this view.
fn covered_nodes(root: &NormalizedNode, range: ByteRange) -> Vec<&NormalizedNode> {
    let mut stack = vec![root];
    let mut nodes = Vec::new();
    while let Some(node) = stack.pop() {
        if node.byte_range.start >= range.end || node.byte_range.end <= range.start {
            continue;
        }
        if range.covers(node.byte_range) {
            nodes.push(node);
        }
        stack.extend(node.children().iter().rev());
    }
    nodes
}

/// Only the terminal member selector is fixed; receivers and direct function names remain renameable.
fn call_selector(call: &NormalizedNode) -> Option<&NormalizedNode> {
    match call.kind {
        "call" | "call_expression" | "invocation_expression" | "application_expression" => {
            member_selector(call.children().first()?)
        }
        "member_call_expression" | "nullsafe_member_call_expression" | "scoped_call_expression" => {
            call.children().iter().rev().find_map(selector_identifier)
        }
        "cascade_call_expression" => call.children().iter().find_map(member_selector),
        _ => None,
    }
}

/// The collaborator a member call is made on: the property, or the
/// handle, at the head of the callee chain. A call whose head is not a
/// name at all — `expect(page.locator(..)).toHaveText(..)` — has no
/// receiver here, so nothing can excuse a changed operation on it.
fn call_receiver(call: &NormalizedNode) -> Option<&NormalizedNode> {
    let callee = call.children().first()?;
    let _selector = member_selector(callee)?;
    let head = callee.children().first()?;
    member_selector(head).or_else(|| selector_identifier(head))
}

/// The member-access productions preserved by the supported normalizers.
fn member_selector(member: &NormalizedNode) -> Option<&NormalizedNode> {
    match member.kind {
        "member_expression"
        | "null_aware_member_expression"
        | "cascade_member_expression"
        | "cascade_null_aware_member_expression"
        | "member_access_expression"
        | "field_expression"
        | "attribute"
        | "selector_expression"
        | "dot_expression" => member.children().last().and_then(selector_identifier),
        _ => None,
    }
}

/// A generic method's type arguments are not its name; a qualified selector ends at its last name.
fn selector_identifier(node: &NormalizedNode) -> Option<&NormalizedNode> {
    match node.kind {
        IDENTIFIER_KIND => Some(node),
        "generic_name" => node.children().first().and_then(selector_identifier),
        "long_identifier" | "long_identifier_or_op" | "property_or_ident" => {
            node.children().last().and_then(selector_identifier)
        }
        _ => None,
    }
}

/// Names whose declarations are themselves copied may be renamed along with their callers.
fn declared_names<'src>(nodes: &[&NormalizedNode], source: &'src [u8]) -> BTreeSet<&'src [u8]> {
    nodes
        .iter()
        .filter_map(|node| declaration_name(node))
        .filter_map(|name| source.get(name.byte_range.start..name.byte_range.end))
        .collect()
}

/// Declaration names precede their parameter list, independent of return types and modifiers.
fn declaration_name(node: &NormalizedNode) -> Option<&NormalizedNode> {
    if !CALLABLE_DECLARATIONS.contains(&node.kind) {
        return None;
    }
    node.children()
        .windows(DECLARATION_NEIGHBORS)
        .find_map(|pair| {
            if parameter_list(pair.last()?.kind) {
                selector_identifier(pair.first()?)
            } else {
                None
            }
        })
}

/// Parameter and generic-parameter productions adjacent to an authored callable name.
fn parameter_list(kind: &str) -> bool {
    matches!(
        kind,
        "parameters"
            | "parameter_list"
            | "formal_parameters"
            | "formal_parameter_list"
            | "type_parameters"
            | "type_parameter_list"
            | "argument_patterns"
            | "type_arguments"
    )
}

#[cfg(test)]
#[path = "call_targets/tests.rs"]
mod tests;
