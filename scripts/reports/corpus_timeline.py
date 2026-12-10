#!/usr/bin/env python3
"""Scan the pinned corpus with released Deslop binaries and chart cost per language over time.

For each release tag: download that release's darwin-arm64 VSIX, take its `deslop`
CLI, and scan every checkout under `.corpus/version-compare/repos/` (each pinned at
its register commit) under `/usr/bin/time -l`, one scan at a time, with the target's
deslop cache deleted first. Raw rows go to a resumable JSONL log; `--render` turns
the log into `docs/reports/corpus-timeline.csv`, one SVG chart per measure and
`docs/reports/corpus-timeline.md`. The x axis is the release tag's commit date.
Every figure is read from `time -l`; nothing is typed.

Usage: python3 scripts/reports/corpus_timeline.py --tags v0.40.0 v0.52.3
       python3 scripts/reports/corpus_timeline.py --render
"""
import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[2]
REPOS = ROOT / ".corpus/version-compare/repos"
LOG = ROOT / ".corpus/timeline/runs.jsonl"
BIN_CACHE = ROOT / ".corpus/timeline/bin"
OUT = ROOT / "docs/reports"
REGISTERS = [ROOT / "corpus/register", ROOT / "corpus/judging-queue.json"]
SCAN_TIMEOUT_SECONDS = 900
GENERATOR = "scripts/reports/corpus_timeline.py"
ACCEPTED_EXITS = {0, 3}
OPTIONAL_FLAGS = [["--no-incremental"], ["--no-fail-over"], ["--embeddings", "off"]]
TIME_FIELDS = {
    "wall_s": re.compile(r"([\d.]+)\s+real"),
    "user_s": re.compile(r"([\d.]+)\s+user"),
    "sys_s": re.compile(r"([\d.]+)\s+sys"),
    "rss_bytes": re.compile(r"(\d+)\s+maximum resident set size"),
    "footprint_bytes": re.compile(r"(\d+)\s+peak memory footprint"),
}


def languages():
    """slug → language, read from every register and the judging queue."""
    found = {}
    for path in sorted(REGISTERS[0].glob("*.json")):
        entry = json.loads(path.read_text())
        if isinstance(entry, dict) and "url" in entry:
            found[entry["url"].rstrip("/").removesuffix(".git").rsplit("/", 1)[-1]] = entry["language"]
    queue = json.loads(REGISTERS[1].read_text())
    for entry in queue if isinstance(queue, list) else queue.get("repositories", []):
        found.setdefault(entry["url"].rstrip("/").removesuffix(".git").rsplit("/", 1)[-1], entry["language"])
    return {slug: found.get(slug, "unknown").lower() for slug in sorted(p.name for p in REPOS.iterdir())}


def tag_date(tag):
    """ISO commit date of the commit `tag` points at."""
    return subprocess.run(["git", "-C", str(ROOT), "log", "-1", "--format=%cI", f"{tag}^{{commit}}"],
                          capture_output=True, text=True, check=True).stdout.strip()


def binary_for(tag):
    """The released CLI for `tag`, downloaded once and cached."""
    target = BIN_CACHE / tag / "deslop"
    if target.exists():
        return target
    with tempfile.TemporaryDirectory() as scratch:
        version = tag.removeprefix("v")
        subprocess.run(["gh", "release", "download", tag, "-R", "Nimblesite/Deslop", "-D", scratch,
                        "-p", f"deslop-live-{version}-darwin-arm64.vsix"], check=True)
        with zipfile.ZipFile(next(Path(scratch).glob("*.vsix"))) as vsix:
            member = next(n for n in vsix.namelist() if n.endswith("darwin-arm64/deslop"))
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(vsix.read(member))
    target.chmod(0o755)
    return target


def flags_for(binary):
    """The run flags this binary's `--help` lists, so old releases get the same settings."""
    help_text = subprocess.run([str(binary), "--help"], capture_output=True, text=True).stdout
    return [arg for flag in OPTIONAL_FLAGS if flag[0] in help_text for arg in flag]


def scan(binary, flags, repo):
    """One measured scan; returns the parsed `time -l` fields plus status."""
    shutil.rmtree(repo / ".deslop", ignore_errors=True)
    with tempfile.TemporaryDirectory() as out:
        command = ["/usr/bin/time", "-l", str(binary), str(repo), "--output", f"{out}/report", *flags]
        try:
            done = subprocess.run(command, capture_output=True, text=True, timeout=SCAN_TIMEOUT_SECONDS)
        except subprocess.TimeoutExpired:
            return {"status": "timeout"}
        finally:
            shutil.rmtree(repo / ".deslop", ignore_errors=True)
    fields = {name: float(m.group(1)) for name, rx in TIME_FIELDS.items() if (m := rx.search(done.stderr))}
    return {"status": "ok" if done.returncode in ACCEPTED_EXITS else f"exit {done.returncode}", **fields}


def done_keys():
    """(tag, repo) pairs already in the log."""
    if not LOG.exists():
        return set()
    return {(row["tag"], row["repo"]) for row in map(json.loads, LOG.read_text().splitlines())}


def measure(tags):
    """Scan every repo with every tag's binary, appending each row as it lands."""
    LOG.parent.mkdir(parents=True, exist_ok=True)
    langs, seen = languages(), done_keys()
    for tag in tags:
        binary = binary_for(tag)
        flags, date = flags_for(binary), tag_date(tag)
        for repo, language in langs.items():
            if (tag, repo) in seen:
                continue
            row = {"tag": tag, "date": date, "repo": repo, "language": language, **scan(binary, flags, REPOS / repo)}
            with LOG.open("a") as log:
                log.write(json.dumps(row) + "\n")
            print(json.dumps(row), flush=True)


if __name__ == "__main__":
    from corpus_timeline_render import render

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tags", nargs="*", default=[])
    parser.add_argument("--render", action="store_true")
    args = parser.parse_args()
    measure(args.tags)
    if args.render:
        render(LOG, OUT, GENERATOR)
