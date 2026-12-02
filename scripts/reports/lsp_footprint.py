#!/usr/bin/env python3
"""Measure a real `deslop-lsp`'s physical footprint across saved edits, emitting Markdown.

Owns one server on a workspace copy, waits for the cold pass, then appends one
function to one file per edit and samples the process with macOS `vmmap`
(physical footprint and its peak) and `heap` (live malloc bytes; zero when the
binary's allocator is not the system one) every `--every` edits
([LIVE-SCHEDULER-HEAP-STEADY], [LIVE-SCHEDULER-HEAP-RETURN]). A flat live heap
with a bounded footprint is a steady session; a live heap that climbs is a leak.
Every figure is read from the process; nothing is typed.

Usage: python3 scripts/reports/lsp_footprint.py --workspace COPY \
    --file crates/deslop-core/src/state.rs --binary target/release/deslop-lsp \
    --label head --report docs/reports/lsp-footprint.md
"""
import argparse
import hashlib
from pathlib import Path
import queue
import re
import subprocess
import threading
import time

from idle_churn import ROOT, boot, receive

DEFAULT_EDITS = 30
DEFAULT_EVERY = 3
PASS_SECONDS = 12
SETTLE_SECONDS = 5
BOOT_TIMEOUT_SECONDS = 1800
EXIT_TIMEOUT_SECONDS = 60
BYTES_PER_MIB = 1024 * 1024
DEFAULT_REPORT = ROOT / "docs/reports/lsp-footprint.md"
APPEND = "\npub fn footprint_probe_{edit}() -> usize {{ {edit} }}\n"
FOOTPRINT = re.compile(r"Physical footprint:\s+(\S+)")
PEAK = re.compile(r"Physical footprint \(peak\):\s+(\S+)")
LIVE = re.compile(r"All zones: \d+ nodes \((\d+) bytes\)")
GENERATOR = "scripts/reports/lsp_footprint.py"


def sample(pid, label):
    """One row: footprint, its peak, and live malloc MiB of `pid`."""
    vmmap = subprocess.run(["vmmap", "--summary", str(pid)], capture_output=True, text=True).stdout
    heap = subprocess.run(["heap", "-s", str(pid)], capture_output=True, text=True).stdout
    live = LIVE.search(heap)
    live_mib = int(live.group(1)) // BYTES_PER_MIB if live else 0
    return (label, FOOTPRINT.search(vmmap).group(1), PEAK.search(vmmap).group(1), live_mib)


def run_edits(child, args, target):
    """Cold pass, then `--edits` saved edits, sampling every `--every`."""
    original = target.read_text()
    rows = [sample(child.pid, "cold pass")]
    try:
        for edit in range(1, args.edits + 1):
            target.write_text(original + APPEND.format(edit=edit))
            time.sleep(PASS_SECONDS)
            if edit % args.every == 0:
                time.sleep(SETTLE_SECONDS)
                rows.append(sample(child.pid, f"edit {edit}"))
    finally:
        target.write_text(original)
    return rows


def write_report(args, rows):
    """Append one labelled table to the report."""
    digest = hashlib.sha256(args.binary.read_bytes()).hexdigest()[:16]
    lines = [f"\n## {args.label}\n", f"- binary: `{args.binary}` (sha256 `{digest}`)",
             f"- workspace: {sum(1 for _ in args.workspace.rglob('*') if _.is_file())} files",
             f"- generator: `{GENERATOR}`\n",
             "| When | Physical footprint | Footprint peak | Live malloc (MiB) |",
             "|---|---|---|---|"]
    lines += [f"| {label} | {footprint} | {peak} | {live} |" for label, footprint, peak, live in rows]
    with args.report.open("a") as report:
        report.write("\n".join(lines) + "\n")


def arguments():
    """Parse the command line."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--file", required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--label", required=True)
    parser.add_argument("--edits", type=int, default=DEFAULT_EDITS)
    parser.add_argument("--every", type=int, default=DEFAULT_EVERY)
    parser.add_argument("--report", type=Path, default=DEFAULT_REPORT)
    return parser.parse_args()


def main():
    """Own the child, measure, and close its transport."""
    args = arguments()
    args.workspace = args.workspace.resolve()
    child = subprocess.Popen([str(args.binary), str(args.workspace), "--stdio"],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    messages, observed = queue.Queue(), []
    reader = threading.Thread(target=receive, args=(child.stdout, messages), daemon=True)
    reader.start()
    try:
        boot(child, messages, observed, root=args.workspace, timeout=BOOT_TIMEOUT_SECONDS)
        rows = run_edits(child, args, args.workspace / args.file)
    finally:
        child.stdin.close()
        child.wait(timeout=EXIT_TIMEOUT_SECONDS)
        reader.join()
    write_report(args, rows)
    print(args.report)


if __name__ == "__main__":
    main()
