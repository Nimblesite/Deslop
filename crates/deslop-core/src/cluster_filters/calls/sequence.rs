//! Ordered-call scenario scaffolding classification.

use std::sync::Arc;

use super::{
    call_sequence, same_call_headers, sequence_position_differs, varies_interpolation, CallShape,
};
use crate::cluster_filters::{snippets::CallSequence, ParseCache, Snippet};

/// Detects body-range clusters whose contained call sequence has the
/// same callees but intentionally different literal test data.
///
/// Every position must vary, except an invariant no-literal adapter whose
/// bound result flows into a later varying call. Such an adapter is connective
/// scenario plumbing, not an independent reusable assertion. An invariant
/// literal-bearing call always blocks suppression, as does any invariant call
/// whose result is not consumed by the varying payload.
pub(super) fn is_literal_variation_call_sequence(
    snippets: &[Snippet<'_>],
    cache: &ParseCache,
) -> bool {
    let Some(first_language) = snippets.first().map(|snippet| snippet.language) else {
        return false;
    };
    let Some(cells) = compatible_call_sequences(snippets, cache) else {
        return false;
    };
    let sequences: Option<Vec<&[CallShape]>> =
        cells.iter().map(|cell| cell.shapes.as_deref()).collect();
    let asserts_result = cells.iter().all(|cell| cell.asserts_result);
    sequences.is_some_and(|sequences| {
        sequence_is_scenario_scaffolding(&sequences, first_language)
            && !(asserts_result && sequence_varies_interpolation(&sequences))
    })
}

/// Resolves member call sequences lazily, stopping at the first inadmissible,
/// empty, or first-call-mismatching member.
fn compatible_call_sequences(
    snippets: &[Snippet<'_>],
    cache: &ParseCache,
) -> Option<Vec<Arc<CallSequence>>> {
    let (first_snippet, rest) = snippets.split_first()?;
    let first = cache.call_sequence(first_snippet, || Some(call_sequence(first_snippet)))?;
    let first_head = leading_call(&first)?;
    let mut cells = Vec::with_capacity(snippets.len());
    cells.push(Arc::clone(&first));
    for snippet in rest {
        let cell = cache.call_sequence(snippet, || Some(call_sequence(snippet)))?;
        let head = leading_call(&cell)?;
        if !same_call_headers(head, first_head, first_snippet.language) {
            return None;
        }
        cells.push(cell);
    }
    Some(cells)
}

/// First call slot of an admissible non-empty sequence; any valid shared prefix
/// has length at least one, so disagreement here rules out the whole cluster.
fn leading_call(cell: &CallSequence) -> Option<&[CallShape]> {
    cell.statements_admissible
        .then_some(cell.shapes.as_deref())
        .flatten()
        .and_then(|shapes| shapes.get(..1))
}

/// Calls every member carries: the length of the shortest sequence.
fn shared_len(sequences: &[&[CallShape]]) -> usize {
    sequences.iter().map(|seq| seq.len()).min().unwrap_or(0)
}

/// True when the members share one ordered call header and every invariant
/// position is only a bound adapter into a later varying position.
pub(super) fn sequence_is_scenario_scaffolding(sequences: &[&[CallShape]], language: &str) -> bool {
    let Some(first) = sequences.first() else {
        return false;
    };
    let shared_len = shared_len(sequences);
    if shared_len == 0 {
        return false;
    }
    // Every member must carry the same ordered call header as a prefix.
    // The overlap collapse selects the *widest* window per run
    // ([PIPELINE-RANK-WORST-FIRST]), so one occurrence may sweep several
    // scenario members: the shared skeleton is the shortest sequence, and
    // the longer members are more of the same scenario, never a reason to
    // decline the suppression the skeleton describes.
    let Some(first_header) = first.get(..shared_len) else {
        return false;
    };
    for sequence in sequences {
        let Some(sequence_header) = sequence.get(..shared_len) else {
            return false;
        };
        if !same_call_headers(sequence_header, first_header, language) {
            return false;
        }
    }
    let varying: Vec<bool> = (0..shared_len)
        .map(|index| sequence_position_differs(sequences, index))
        .collect();
    varying.contains(&true)
        && varying.iter().enumerate().all(|(index, differs)| {
            *differs
                || position_carries_body(sequences, index)
                || invariant_position_flows_to_variation(sequences, &varying, index)
        })
        && !sequence_pair_is_copy_paste(sequences)
}

/// Whether the call at `index` carries a body in any member. Such a
/// wrapper — a test case, a `describe` block — is neutral in the
/// sequence: the calls of its body are the positions that decide, and
/// its own header literal is never payload
/// ([CLONE-NOISE-LITERAL-VARIATION-CALLS]).
fn position_carries_body(sequences: &[&[CallShape]], index: usize) -> bool {
    sequences
        .iter()
        .any(|sequence| sequence.get(index).is_some_and(CallShape::carries_body))
}

/// Whether one invariant no-literal call only adapts a bound value for a
/// later literal-varying call in every member.
fn invariant_position_flows_to_variation(
    sequences: &[&[CallShape]],
    varying: &[bool],
    index: usize,
) -> bool {
    sequences.iter().all(|sequence| {
        let Some(call) = sequence.get(index) else {
            return false;
        };
        !call.carries_string_literal()
            && call.result_binding.as_ref().is_some_and(|binding| {
                sequence
                    .iter()
                    .enumerate()
                    .skip(index.saturating_add(1))
                    .any(|(later, consumer)| {
                        varying.get(later).copied().unwrap_or(false)
                            && consumer.consumed_identifiers.contains(binding)
                    })
            })
    })
}

/// The sequence form of [`pair_is_copy_paste`]: same position, same
/// callee, two members, differing interpolated literal.
fn sequence_pair_is_copy_paste(sequences: &[&[CallShape]]) -> bool {
    sequences.len() == 2 && sequence_varies_interpolation(sequences)
}

/// Whether some position differs by an authored interpolation, at any
/// family size. Beside a shared assertion on the result this is one unit
/// pasted once per resource, so a third copy is reported like a second
/// ([CLONE-NOISE-LITERAL-VARIATION-CALLS-COPIED-UNIT]). Only positions
/// every member carries count, so member order never decides the verdict.
pub(super) fn sequence_varies_interpolation(sequences: &[&[CallShape]]) -> bool {
    (0..shared_len(sequences)).any(|index| {
        let position: Vec<&CallShape> = sequences.iter().filter_map(|seq| seq.get(index)).collect();
        varies_interpolation(&position)
    })
}
