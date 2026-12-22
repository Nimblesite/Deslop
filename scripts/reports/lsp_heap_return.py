#!/usr/bin/env python3
"""[LIVE-SCHEDULER-HEAP-RETURN] Measure reclaimed heap and physical pages on macOS.

Run with python3 scripts/reports/lsp_heap_return.py --binary target/release/deslop-lsp.
Both servers run in temporary directories. The workload is Deslop's own archived
Rust source. No editor, existing workspace or local cache is used by either server.
"""
import argparse
import os
from contextlib import contextmanager
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from edit_cost import binary_digest, files_analysed
from idle_churn import ROOT, boot, is_analysis_state, is_idle, request, start_reader, wait_for
from lsp_footprint import LIVE, drain_messages

CORPUS = "crates/deslop-core/src"
PROBE = "probe.rs"
SAVES = 9
PROBE_VARIANTS = 3
DEADLINE = 180
# A one-file workspace must shed at least half the large corpus's extra live
# bytes from its physical footprint, allowing the rest for allocator slack.
MAX_RETAINED_FRACTION = 0.5
PHYSICAL = re.compile(r"^\s*phys_footprint:\s*(\d+) B$", re.MULTILINE)
ALLOCATOR_OPTIONS = ("MallocNanoZone", "MallocSpaceEfficient", "MallocLargeCache", "MallocAggressiveMadvise")


def snapshot(pid):
    def profile(command):
        return subprocess.check_output([*command, str(pid)], text=True, timeout=DEADLINE)
    footprint = PHYSICAL.search(profile(["footprint", "--noCategories", "-f", "bytes", "-p"]))
    live = LIVE.search(profile(["heap", "-s"]))
    if not footprint or not live:
        raise RuntimeError("Missing kernel phys_footprint or live malloc byte count")
    return int(footprint[1]), int(live[1])


@contextmanager
def running(binary, workspace):
    (workspace / PROBE).write_text(probe_text(0))
    with subprocess.Popen([binary, workspace, "--stdio"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=sys.stderr.buffer) as child:
        messages, observed, reader = start_reader(child.stdout)
        try:
            report = boot(child, messages, observed, root=workspace, timeout=DEADLINE)
            yield child, messages, observed, files_analysed(report)
        finally:
            child.stdin.close()
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            reader.join()


def probe_text(version):
    return f"pub fn probe(value: u64) -> u64 {{ value.saturating_mul({1 + version % PROBE_VARIANTS}) }}\n"


def change(session, mutate):
    _, messages, observed, _ = session
    drain_messages(messages, observed)
    observed.clear()
    mutate()
    wait_for(messages, is_analysis_state("running"), observed, DEADLINE)
    wait_for(messages, is_idle, observed, DEADLINE)


def withdraw_corpus(session, workspace, root, request_id):
    """Move the archived corpus out of `workspace` and return the fresh report."""
    child, messages, observed, _ = session
    change(session, lambda: (workspace / "crates").rename(root / "withdrawn"))
    return request(child, messages, "deslop/reportGet", request_id, observed, DEADLINE)


def parse_darwin_revision_args(description, error_message):
    """Parse `--binary` and `--revision` for macOS-only memory measurement scripts."""
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--revision", default="HEAD")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error(error_message)
    return args


def archive(workspace, revision):
    with tempfile.TemporaryFile() as stream:
        subprocess.run(["git", "archive", "--format=tar", revision, "--", CORPUS], cwd=ROOT,
                       stdout=stream, check=True)
        stream.seek(0)
        subprocess.run(["tar", "-xf", "-", "-C", workspace], stdin=stream, check=True)


def measurements(binary, root, revision):
    workspace = root / "workspace"
    workspace.mkdir()
    with running(binary, workspace) as (child, _, _, count):
        if count != 1:
            raise RuntimeError(f"Expected a one-file baseline, found {count}")
        rows = {"Fresh one-file server": snapshot(child.pid)}
    loaded_measurements(binary, root, revision, rows)
    return rows


def loaded_measurements(binary, root, revision, rows):
    # Use a fresh workspace so the cold measurement cannot read a cached report.
    workspace = root / "loaded"
    workspace.mkdir()
    archive(workspace, revision)
    with running(binary, workspace) as session:
        child, messages, observed, count = session
        if count < 2:
            raise RuntimeError(f"Corpus did not load: {count} files")
        rows[f"After loading {count} files"] = snapshot(child.pid)
        for version in range(1, SAVES + 1):
            change(session, lambda: (workspace / PROBE).write_text(probe_text(version)))
        rows[f"After {SAVES} saves"] = snapshot(child.pid)
        report = withdraw_corpus(session, workspace, root, 3)
        if files_analysed(report) != 1:
            raise RuntimeError(f"Expected one remaining file, found {files_analysed(report)}")
        rows["Same server back to one file"] = snapshot(child.pid)


def main():
    args = parse_darwin_revision_args(__doc__, "This physical-footprint check uses macOS heap and footprint")
    rev = subprocess.check_output(["git", "rev-parse", "--verify", args.revision + "^{commit}"],
                                  cwd=ROOT, text=True).strip()
    binary = args.binary.resolve(strict=True)
    print(f"# LSP memory return\n\nDeslop source `{rev}`, binary SHA-256 `{binary_digest(binary)}`.")
    print("\nAllocator environment: " + ", ".join(
        f"{key}=`{os.environ.get(key, 'unset')}`" for key in ALLOCATOR_OPTIONS))
    with tempfile.TemporaryDirectory(prefix="deslop-return-") as directory:
        rows = measurements(binary, Path(directory).resolve(), rev)
    report_results(rows)


def report_results(rows):
    print("\n| State | Physical bytes | Live malloc bytes |\n|---|---:|---:|")
    for label, (physical, live) in rows.items():
        print(f"| {label} | {physical} | {live} |")
    fresh, _, loaded, final = rows.values()
    released = loaded[1] - final[1]
    surplus = final[0] - fresh[0]
    if final[1] - fresh[1] > MAX_RETAINED_FRACTION * (loaded[1] - fresh[1]):
        sys.exit(f"FAIL: the final live heap still holds {final[1] - fresh[1]} bytes above baseline")
    if released <= 0 or surplus > MAX_RETAINED_FRACTION * released:
        sys.exit(f"FAIL: {released} live bytes released, {surplus} physical bytes above baseline")
    print(f"\nPASS. Released {released} live bytes, with {surplus} physical bytes above baseline.")


if __name__ == "__main__":
    main()
