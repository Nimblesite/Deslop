#!/usr/bin/env python3
"""Measure live heap retained for near-identical historical LSP reports on macOS."""
import argparse
import json
from pathlib import Path
import sys
import tempfile
import time

from idle_churn import request, send, wait_for
from lsp_heap_return import CORPUS, DEADLINE, archive, running, snapshot

HISTORY_GENERATIONS = 8
# Allow two full serialized reports of slack while retaining eight delta baselines.
REPORT_BUDGET = 2


def confirmed_generation(session, file, version, previous):
    """Read generation and buffer version together, even if notifications arrive late."""
    child, messages, observed, _ = session
    deadline = time.monotonic() + DEADLINE
    while (remaining := deadline - time.monotonic()) > 0:
        send(child.stdin, "deslop/reportDelta", {"since_generation": previous}, 50)
        reply = wait_for(messages, lambda m: m.get("id") == 50, observed, remaining)
        observed.clear()
        if "error" in reply:
            raise RuntimeError(reply["error"])
        delta = reply["result"] or {}
        if {"path": str(file), "version": version} in delta.get("analysed_buffers", []):
            return delta["to_generation"]
    raise TimeoutError(f"The server did not confirm editor version {version}")


def apply_edit(session, file, source, version, previous):
    child = session[0]
    text = source + f"\npub fn history_probe() -> usize {{ {version % 3} }}\n"
    send(child.stdin, "textDocument/didChange", {
        "textDocument": {"uri": file.as_uri(), "version": version},
        "contentChanges": [{"text": text}],
    })
    return confirmed_generation(session, file, version, previous)


def profile(binary, root, revision):
    archive(root, revision)
    with running(binary, root) as session:
        return editor_samples(session, root / CORPUS / "state.rs")


def editor_samples(session, file):
    """Measure the live server across the entire replay window, leaving the buffer open."""
    source, uri = file.read_text(), file.as_uri()
    child, messages, observed, _ = session
    send(child.stdin, "textDocument/didOpen", {
        "textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": source},
    })
    generation = confirmed_generation(session, file, 1, 0)
    generations = []
    samples = []
    for edit in range(1, HISTORY_GENERATIONS + 2):
        generation = apply_edit(session, file, source, edit + 1, generation)
        if generations and generation <= generations[-1]:
            raise RuntimeError("The editor did not commit a new report generation")
        generations.append(generation)
        report = request(child, messages, "deslop/reportGet", 20 + edit, observed, DEADLINE)
        observed.clear()
        size = len(json.dumps(report, separators=(",", ":")).encode())
        live = snapshot(child.pid)[1]
        print(f"edit={edit} generation={generation} report_bytes={size} live_bytes={live}", flush=True)
        samples.append((size, live))
    send(child.stdin, "deslop/reportDelta", {"since_generation": generations[0]}, 50)
    response = wait_for(messages, lambda m: m.get("id") == 50, observed, DEADLINE)
    delta = response.get("result") or {}
    if (delta.get("from_generation"), delta.get("to_generation")) != (generations[0], generations[-1]):
        raise RuntimeError("The server could not supply the delta from eight edits ago")
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--revision", default="HEAD")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("This live heap test needs macOS heap and footprint.")
    with tempfile.TemporaryDirectory() as tmp:
        samples = profile(args.binary.resolve(), Path(tmp).resolve(), args.revision)
    sizes, live = zip(*samples)
    if max(sizes) - min(sizes) > min(sizes) // 10:
        sys.exit("Inconclusive: serialized report size changed by more than 10%.")
    growth, budget = live[-1] - live[0], REPORT_BUDGET * max(sizes)
    result = f"live growth {growth:,} B, two-report budget {budget:,} B"
    if growth > budget:
        sys.exit("FAIL: " + result)
    print("PASS:", result)


if __name__ == "__main__":
    main()
