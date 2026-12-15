#!/usr/bin/env python3
"""Chart corpus scan cost per language over time from measurements already recorded.

Runs nothing. Reads every per-repository cost the corpus tooling has already written:
the committed `corpus/history/runs/*.json` scorecards and the `timing.json` each
`scripts/compare-versions.sh` cycle leaves under `.corpus/version-compare/reports/<repo>/<engine>/`.
Each engine commit becomes one point, placed at its commit date (a scorecard whose
commit is no longer in the repository is placed at its run time). Only runs that
covered the full common repository set are charted, so every point sums the same
work. Writes `docs/reports/corpus-timeline*.csv`, three SVG timelines and
`docs/reports/corpus-timeline.md`.

Usage: python3 scripts/reports/corpus_timeline.py
"""
import json
from pathlib import Path
import subprocess

from corpus_timeline_render import render

ROOT = Path(__file__).resolve().parents[2]
COMPARE = ROOT / ".corpus/version-compare/reports"
HISTORY = ROOT / "corpus/history/runs"
REGISTER = ROOT / "corpus/register"
QUEUE = ROOT / "corpus/judging-queue.json"
OUT = ROOT / "docs/reports"
MS_PER_S = 1000


def slug(url):
    """Repository folder name from its clone URL."""
    return url.rstrip("/").removesuffix(".git").rsplit("/", 1)[-1]


def languages():
    """slug → language from the registers and the judging queue."""
    entries = [json.loads(p.read_text()) for p in sorted(REGISTER.glob("*.json"))]
    queue = json.loads(QUEUE.read_text())
    entries += queue if isinstance(queue, list) else queue.get("repositories", [])
    return {slug(e["url"]): e["language"].lower() for e in entries if isinstance(e, dict) and "url" in e}


def commit_info(sha, fallback):
    """(ISO commit date, release tag or '') for `sha`; `fallback` date when the commit is gone."""
    git = ["git", "-C", str(ROOT)]
    date = subprocess.run([*git, "log", "-1", "--format=%cI", sha], capture_output=True, text=True).stdout.strip()
    tag = subprocess.run([*git, "tag", "--points-at", sha, "--list", "v*"], capture_output=True, text=True).stdout
    return date or fallback, (tag.split() or [""])[-1]


def row(sha, date, tag, repo, language, cost):
    """One scan, normalised from either source."""
    return {"engine": sha[:12], "tag": tag, "date": date, "repo": repo, "language": language,
            "wall_s": cost["elapsed_ms"] / MS_PER_S, "cpu_s": cost["cpu_seconds"], "rss_mb": cost["peak_rss_mb"]}


def from_compare(langs):
    """Rows from every compare cycle's `timing.json`."""
    rows = []
    for timing in sorted(COMPARE.glob("*/*/timing.json")):
        repo, sha = timing.parent.parent.name, timing.parent.name
        date, tag = commit_info(sha, "")
        rows.append(row(sha, date, tag, repo, langs.get(repo, "unknown"), json.loads(timing.read_text())))
    return rows


def from_history():
    """Rows from every committed corpus scorecard."""
    rows = []
    for path in sorted(HISTORY.glob("*.json")):
        run = json.loads(path.read_text())
        sha = run["source"]["commit"]
        date, tag = commit_info(sha, run["generated_at"])
        rows += [row(sha, date, run["source"]["version"] or tag, r["name"], r["language"].lower(), r["cost"])
                 for r in run["repos"]]
    return rows


if __name__ == "__main__":
    render(from_history() + from_compare(languages()), OUT, "scripts/reports/corpus_timeline.py")
