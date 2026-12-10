"""Render the corpus timeline log into CSV, per-measure SVG timelines and a Markdown report.

Per release tag and language: wall and CPU seconds are summed over that language's
repositories, memory is the largest single scan. A language point is plotted only
when every one of its scans in that release finished; the table marks the rest.
"""
from collections import defaultdict
import csv
from datetime import datetime
import json

BYTES_PER_MB = 1_000_000
WIDTH, HEIGHT = 960, 480
LEFT, RIGHT, TOP, BOTTOM = 70, 150, 40, 60
PALETTE = ["#2a6fdb", "#e8590c", "#2b8a3e", "#c2255c", "#7048e8", "#0b7285",
           "#e67700", "#5c940d", "#862e9c", "#495057", "#d6336c", "#1864ab"]
MEASURES = [
    ("wall_s", "Wall time per language (s, summed over its repos)", "corpus-timeline-wall.svg"),
    ("cpu_s", "CPU time per language (s, summed over its repos)", "corpus-timeline-cpu.svg"),
    ("footprint_mb", "Peak memory footprint per language (MB, largest repo)", "corpus-timeline-memory.svg"),
]


def load(log):
    """Raw rows from the JSONL log."""
    return [json.loads(line) for line in log.read_text().splitlines()]


def aggregate(rows):
    """{(tag, language): point}, with `complete` False when any scan failed."""
    groups = defaultdict(list)
    for row in rows:
        groups[(row["tag"], row["language"])].append(row)
    return {key: summarise(members) for key, members in groups.items()}


def summarise(members):
    """One language point from its scans."""
    ok = [m for m in members if m["status"] == "ok"]
    return {"date": members[0]["date"], "repos": len(members), "complete": len(ok) == len(members),
            "wall_s": round(sum(m["wall_s"] for m in ok), 2),
            "cpu_s": round(sum(m.get("user_s", 0) + m.get("sys_s", 0) for m in ok), 2),
            "footprint_mb": round(max((m.get("footprint_bytes", 0) for m in ok), default=0) / BYTES_PER_MB),
            "rss_mb": round(max((m.get("rss_bytes", 0) for m in ok), default=0) / BYTES_PER_MB)}


def write_csv(rows, points, out):
    """Raw per-scan rows and per-language points, both as CSV."""
    with (out / "corpus-timeline-scans.csv").open("w", newline="") as handle:
        writer = csv.writer(handle)
        writer.writerow(["tag", "date", "repo", "language", "status", "wall_s", "cpu_s", "footprint_mb", "rss_mb"])
        for r in sorted(rows, key=lambda r: (r["date"], r["repo"])):
            writer.writerow([r["tag"], r["date"], r["repo"], r["language"], r["status"], r.get("wall_s", ""),
                             round(r.get("user_s", 0) + r.get("sys_s", 0), 2),
                             round(r.get("footprint_bytes", 0) / BYTES_PER_MB), round(r.get("rss_bytes", 0) / BYTES_PER_MB)])
    with (out / "corpus-timeline.csv").open("w", newline="") as handle:
        writer = csv.writer(handle)
        writer.writerow(["tag", "date", "language", "repos", "complete", "wall_s", "cpu_s", "footprint_mb", "rss_mb"])
        for (tag, lang), p in sorted(points.items(), key=lambda kv: (kv[1]["date"], kv[0][1])):
            writer.writerow([tag, p["date"], lang, p["repos"], p["complete"], p["wall_s"], p["cpu_s"],
                             p["footprint_mb"], p["rss_mb"]])


def epoch(date):
    """Seconds since epoch of an ISO date."""
    return datetime.fromisoformat(date).timestamp()


def series(points, measure):
    """{language: [(epoch, value, tag)]} over complete points only."""
    lines = defaultdict(list)
    for (tag, lang), p in points.items():
        if p["complete"]:
            lines[lang].append((epoch(p["date"]), p[measure], tag))
    return {lang: sorted(values) for lang, values in sorted(lines.items())}


def scale(lo, hi, out_lo, out_hi):
    """Linear map from [lo, hi] onto [out_lo, out_hi]."""
    span = (hi - lo) or 1
    return lambda v: out_lo + (v - lo) * (out_hi - out_lo) / span


def axes(xs, tags, ymax, title, y):
    """Frame, title, y gridlines and one x tick per release."""
    parts = [f'<text x="{LEFT}" y="24" font-size="16" font-weight="600">{title}</text>']
    for step in range(6):
        value = ymax * step / 5
        parts.append(f'<line x1="{LEFT}" x2="{WIDTH - RIGHT}" y1="{y(value):.1f}" y2="{y(value):.1f}" stroke="#ddd"/>'
                     f'<text x="{LEFT - 8}" y="{y(value) + 4:.1f}" font-size="11" text-anchor="end">{value:.0f}</text>')
    for at, tag in sorted(tags.items()):
        parts.append(f'<text transform="translate({xs(at):.1f},{HEIGHT - BOTTOM + 14}) rotate(45)" '
                     f'font-size="10">{tag}</text>')
    return parts


def chart(points, measure, title):
    """One SVG timeline: x = release date, one line per language."""
    lines = series(points, measure)
    values = [v for line in lines.values() for v in line]
    tags = {at: tag for at, _, tag in values}
    xs = scale(min(tags), max(tags), LEFT, WIDTH - RIGHT)
    ymax = max(v for _, v, _ in values) * 1.05
    y = scale(0, ymax, HEIGHT - BOTTOM, TOP)
    parts = axes(xs, tags, ymax, title, y)
    for index, (lang, line) in enumerate(lines.items()):
        colour = PALETTE[index % len(PALETTE)]
        path = " ".join(f"{xs(at):.1f},{y(v):.1f}" for at, v, _ in line)
        parts.append(f'<polyline points="{path}" fill="none" stroke="{colour}" stroke-width="2"/>')
        parts += [f'<circle cx="{xs(at):.1f}" cy="{y(v):.1f}" r="3" fill="{colour}"><title>{lang} {tag}: {v}</title></circle>'
                  for at, v, tag in line]
        parts.append(f'<text x="{WIDTH - RIGHT + 10}" y="{TOP + 16 * index}" font-size="12" fill="{colour}">{lang}</text>')
    body = "\n".join(parts)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {HEIGHT}" font-family="sans-serif" '
            f'style="background:#fff">\n{body}\n</svg>\n')


def table(points, measure):
    """Markdown table: one row per release, one column per language."""
    langs = sorted({lang for _, lang in points})
    tags = sorted({(p["date"], tag) for (tag, _), p in points.items()})
    rows = ["| Release | Date | " + " | ".join(langs) + " |", "|---|---|" + "---:|" * len(langs)]
    for date, tag in tags:
        cells = [cell(points.get((tag, lang)), measure) for lang in langs]
        rows.append(f"| {tag} | {date[:10]} | " + " | ".join(cells) + " |")
    return rows


def cell(point, measure):
    """A table cell; an incomplete language is flagged, never hidden."""
    if point is None:
        return "—"
    return f"{point[measure]}" if point["complete"] else f"{point[measure]} ✗"


def render(log, out, generator):
    """Write CSV, SVGs and the Markdown report."""
    rows = load(log)
    points = aggregate(rows)
    write_csv(rows, points, out)
    lines = ["# Corpus cost timeline by language", "",
             f"Generated by `{generator}` from {len(rows)} scans of the pinned corpus "
             "(`.corpus/version-compare/repos/`, each at its register commit) with each release's own darwin-arm64 "
             "CLI from its VSIX, one scan at a time under `/usr/bin/time -l`, cache deleted first. "
             "X = release commit date. ✗ = at least one of that language's scans failed or hit the "
             "timeout, so the sum is partial and the point is left off the chart.", "",
             "Raw data: [corpus-timeline-scans.csv](corpus-timeline-scans.csv) (per scan), "
             "[corpus-timeline.csv](corpus-timeline.csv) (per language).", ""]
    for measure, title, svg in MEASURES:
        (out / svg).write_text(chart(points, measure, title))
        lines += [f"## {title}", "", f"![{title}]({svg})", "", *table(points, measure), ""]
    failures = [r for r in rows if r["status"] != "ok"]
    lines += ["## Failed scans", ""] + ([f"- {r['tag']} {r['repo']}: {r['status']}" for r in failures] or ["None."])
    (out / "corpus-timeline.md").write_text("\n".join(lines) + "\n")
