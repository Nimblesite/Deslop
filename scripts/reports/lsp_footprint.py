#!/usr/bin/env python3
"""Measure a real `deslop-lsp`'s physical footprint across saved edits, emitting Markdown.

Owns one server on a workspace copy, waits for the cold pass, then appends one
function to one file per edit and samples the process with macOS `vmmap`
(physical footprint and its peak) and `heap` (live malloc bytes; zero when the
binary's allocator is not the system one) every `--every` edits, and counts
unreachable heap bytes with `leaks`: any at all fails the run
([LIVE-SCHEDULER-HEAP-STEADY], [LIVE-SCHEDULER-HEAP-RETURN]). Beside them goes
the last `footprint_mib` the server logged itself ([OBSERVE-FOOTPRINT]), so the
report shows whether the log and the OS agree. A flat live heap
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
import tempfile
import time

from idle_churn import ROOT, add_edit_target_args, append_report, boot, is_idle, lsp_transport, wait_for

DEFAULT_EDITS = 30
DEFAULT_EVERY = 3
PASS_TIMEOUT_SECONDS = 600
SETTLE_SECONDS = 5
BOOT_TIMEOUT_SECONDS = 1800
EXIT_TIMEOUT_SECONDS = 60
BYTES_PER_MIB = 1024 * 1024
DEFAULT_REPORT = ROOT / "docs/reports/lsp-footprint.md"
APPEND_RUST = "\npub fn footprint_probe_{edit}() -> usize {{ {edit} }}\n"
APPEND_DART = "\nint footprintProbe{edit}() => {edit};\n"
FOOTPRINT = re.compile(r"Physical footprint:\s+(\S+)")
PEAK = re.compile(r"Physical footprint \(peak\):\s+(\S+)")
LIVE = re.compile(r"All zones: \d+ nodes \((\d+) bytes\)")
LEAK_COUNT = re.compile(r"^Process \d+: \d+ leaks? for \d+ total leaked bytes\.$", re.MULTILINE)
LEAK_NODE = re.compile(r"^ +\d+ \([^)]*\) (ROOT LEAK: )?.*\[(\d+)\]", re.MULTILINE)
# A hash table is held by one pointer to its control bytes. From 16,384 buckets
# up, `leaks` does not follow that pointer and calls the live table leaked. Such
# a table always takes more than 32 KiB, so only trees rooted in smaller blocks
# are leaks for certain; a larger one that leaks shows as live malloc growth.
MAX_CERTAIN_ROOT_BYTES = 32 * 1024
LOGGED = re.compile(r"footprint_mib=(\d+)")
GENERATOR = "scripts/reports/lsp_footprint.py"


def certain_leaks(listing):
    """Bytes in the leak trees of `listing` whose root is small enough to trust."""
    total, trusted = 0, False
    for root, size in LEAK_NODE.findall(listing):
        trusted = int(size) <= MAX_CERTAIN_ROOT_BYTES if root else trusted
        total += int(size) if trusted else 0
    return total


def leaked_bytes(pid):
    """Heap bytes of `pid` nothing points at any more, counted by macOS `leaks`."""
    result = subprocess.run(["leaks", str(pid)], capture_output=True, text=True)
    if not LEAK_COUNT.search(result.stdout):
        raise RuntimeError(f"leaks gave no count for the server: {result.stderr.strip()}")
    return certain_leaks(result.stdout)


def sample(pid, label, log):
    """One row: footprint, its peak, live malloc MiB and leaked bytes of `pid`, and its last logged footprint."""
    vmmap = subprocess.run(["vmmap", "--summary", str(pid)], capture_output=True, text=True).stdout
    heap = subprocess.run(["heap", "-s", str(pid)], capture_output=True, text=True).stdout
    live = LIVE.search(heap)
    live_mib = int(live.group(1)) // BYTES_PER_MIB if live else 0
    logged = LOGGED.findall(log.read_text())
    return (label, FOOTPRINT.search(vmmap).group(1), PEAK.search(vmmap).group(1), live_mib,
            leaked_bytes(pid), logged[-1] if logged else "none")


def append_template(args, target):
    """Language-appropriate probe function template for `target`."""
    if args.append is not None:
        return args.append
    return APPEND_DART if target.suffix == ".dart" else APPEND_RUST


def drain_messages(messages, observed):
    """Consume any queued notifications before triggering the next edit."""
    while True:
        try:
            observed.append(messages.get_nowait())
        except queue.Empty:
            return


def run_edits(child, messages, observed, args, target, log):
    """Cold pass, then `--edits` saved edits, sampling every `--every`."""
    original = target.read_text()
    template = append_template(args, target)
    rows = [sample(child.pid, "cold pass", log)]
    try:
        for edit in range(1, args.edits + 1):
            drain_messages(messages, observed)
            target.write_text(original + template.format(edit=edit))
            wait_for(messages, is_idle, observed, PASS_TIMEOUT_SECONDS)
            if edit % args.every == 0:
                time.sleep(SETTLE_SECONDS)
                rows.append(sample(child.pid, f"edit {edit}", log))
    finally:
        target.write_text(original)
    return rows


def write_report(args, rows):
    """Append one labelled table to the report."""
    digest = hashlib.sha256(args.binary.read_bytes()).hexdigest()[:16]
    lines = [f"\n## {args.label}\n", f"- binary: `{args.binary}` (sha256 `{digest}`)",
             f"- workspace: {sum(1 for _ in args.workspace.rglob('*') if _.is_file())} files",
             f"- generator: `{GENERATOR}`\n",
             "| When | Physical footprint | Footprint peak | Live malloc (MiB) | Leaked bytes "
             "| Last logged footprint (MiB) |",
             "|---|---|---|---|---|---|"]
    lines += [f"| {label} | {footprint} | {peak} | {live} | {leaked} | {logged} |"
              for label, footprint, peak, live, leaked, logged in rows]
    append_report(args.report, lines)


def arguments():
    """Parse the command line."""
    parser = argparse.ArgumentParser(description=__doc__)
    add_edit_target_args(parser, report_default=DEFAULT_REPORT)
    parser.add_argument("--edits", type=int, default=DEFAULT_EDITS)
    parser.add_argument("--every", type=int, default=DEFAULT_EVERY)
    return parser.parse_args()


def main():
    """Own the child, measure, and close its transport."""
    args = arguments()
    args.workspace = args.workspace.resolve()
    log_file = tempfile.NamedTemporaryFile(prefix="lsp-footprint-", suffix=".log", delete=False)
    log = Path(log_file.name)
    command = [str(args.binary), str(args.workspace), "--stdio"]
    try:
        with lsp_transport(command, log_file, EXIT_TIMEOUT_SECONDS) as (child, messages, observed):
            boot(child, messages, observed, root=args.workspace, timeout=BOOT_TIMEOUT_SECONDS)
            rows = run_edits(child, messages, observed, args, args.workspace / args.file, log)
    finally:
        log_file.close()
        log.unlink()
    write_report(args, rows)
    print(args.report)
    if any(leaked for _, _, _, _, leaked, _ in rows):
        raise SystemExit("FAIL: the server holds heap nothing points at")


if __name__ == "__main__":
    main()
