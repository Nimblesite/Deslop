"""Render recorded corpus scans into CSV, per-measure SVG timelines and a Markdown report.

Anchor set: the repositories of the earliest run. Every run is charted over exactly
those repositories, so each point sums the same work; a run missing any of them is
listed, not charted. Per language, wall and CPU seconds are summed over its anchor
repositories and memory is the largest single scan.
"""
from collections import defaultdict
import csv
from datetime import datetime

WIDTH, HEIGHT = 1000, 500
LEFT, RIGHT, TOP, BOTTOM = 70, 150, 40, 90
PALETTE = ["#2a6fdb", "#e8590c", "#2b8a3e", "#c2255c", "#7048e8", "#0b7285",
           "#e67700", "#5c940d", "#862e9c", "#495057", "#d6336c", "#1864ab"]
MEASURES = [
    ("wall_s", "Wall time per language (s, summed over its repos)", "corpus-timeline-wall.svg"),
    ("cpu_s", "CPU time per language (s, summed over its repos)", "corpus-timeline-cpu.svg"),
    ("rss_mb", "Peak memory per language (MB, largest repo)", "corpus-timeline-memory.svg"),
]
CSV_SCANS = ["engine", "tag", "date", "repo", "language", "wall_s", "cpu_s", "rss_mb"]
CSV_POINTS = ["engine", "tag", "date", "language", "repos", "wall_s", "cpu_s", "rss_mb"]


def runs(rows):
    """{engine: {repo: row}}."""
    grouped = defaultdict(dict)
    for r in rows:
        grouped[r["engine"]][r["repo"]] = r
    return grouped


def anchor(grouped):
    """Repositories of the earliest run, and the runs that cover all of them."""
    first = min(grouped.values(), key=lambda scans: next(iter(scans.values()))["date"])
    repos = set(first)
    return repos, {e: s for e, s in grouped.items() if repos <= set(s)}


def points(charted, repos):
    """{(engine, language): point} over the anchor repositories."""
    found = {}
    for engine, scans in charted.items():
        by_lang = defaultdict(list)
        for repo in repos:
            by_lang[scans[repo]["language"]].append(scans[repo])
        for lang, members in by_lang.items():
            head = members[0]
            found[(engine, lang)] = {"tag": head["tag"], "date": head["date"], "repos": len(members),
                                     "wall_s": round(sum(m["wall_s"] for m in members), 2),
                                     "cpu_s": round(sum(m["cpu_s"] for m in members), 2),
                                     "rss_mb": max(m["rss_mb"] for m in members)}
    return found


def label(engine, tag):
    """Release tag when the commit is one, else the short commit."""
    return tag or engine[:8]


def write_csv(rows, found, out):
    """Per-scan and per-language-point CSVs."""
    with (out / "corpus-timeline-scans.csv").open("w", newline="") as handle:
        writer = csv.DictWriter(handle, CSV_SCANS, lineterminator="\n")
        writer.writeheader()
        writer.writerows(sorted(rows, key=lambda r: (r["date"], r["repo"])))
    with (out / "corpus-timeline.csv").open("w", newline="") as handle:
        writer = csv.DictWriter(handle, CSV_POINTS, lineterminator="\n")
        writer.writeheader()
        writer.writerows({"engine": e, "language": lang, **{k: p[k] for k in CSV_POINTS[1:] if k in p}}
                         for (e, lang), p in sorted(found.items(), key=lambda kv: (kv[1]["date"], kv[0][1])))


def scale(lo, hi, out_lo, out_hi):
    """Linear map from [lo, hi] onto [out_lo, out_hi]."""
    span = (hi - lo) or 1
    return lambda v: out_lo + (v - lo) * (out_hi - out_lo) / span


def frame(ticks, ymax, title, xs, y):
    """Title, y gridlines and one x tick per run."""
    parts = [f'<text x="{LEFT}" y="24" font-size="16" font-weight="600">{title}</text>']
    for step in range(6):
        value = ymax * step / 5
        parts.append(f'<line x1="{LEFT}" x2="{WIDTH - RIGHT}" y1="{y(value):.1f}" y2="{y(value):.1f}" stroke="#ddd"/>'
                     f'<text x="{LEFT - 8}" y="{y(value) + 4:.1f}" font-size="11" text-anchor="end">{value:.0f}</text>')
    for at, text in sorted(ticks.items()):
        parts.append(f'<text transform="translate({xs(at):.1f},{HEIGHT - BOTTOM + 14}) rotate(50)" '
                     f'font-size="10">{text}</text>')
    return parts


def chart(found, measure, title):
    """One SVG timeline: x = commit date, one line per language."""
    lines = defaultdict(list)
    for (engine, lang), p in found.items():
        at = datetime.fromisoformat(p["date"]).timestamp()
        lines[lang].append((at, p[measure], f'{label(engine, p["tag"])} {p["date"][:10]}'))
    every = {at: text for line in lines.values() for at, _, text in line}
    first = min(every)
    ticks = {at: text for at, text in every.items() if text.startswith("v") or at == first}
    xs = scale(min(ticks), max(ticks), LEFT, WIDTH - RIGHT)
    ymax = max(v for line in lines.values() for _, v, _ in line) * 1.05
    y = scale(0, ymax, HEIGHT - BOTTOM, TOP)
    parts = frame(ticks, ymax, title, xs, y)
    for index, (lang, line) in enumerate(sorted(lines.items())):
        colour = PALETTE[index % len(PALETTE)]
        line.sort()
        parts.append(f'<polyline points="{" ".join(f"{xs(a):.1f},{y(v):.1f}" for a, v, _ in line)}" '
                     f'fill="none" stroke="{colour}" stroke-width="2"/>')
        parts += [f'<circle cx="{xs(a):.1f}" cy="{y(v):.1f}" r="3" fill="{colour}"><title>{lang} {t}: {v}</title></circle>'
                  for a, v, t in line]
        parts.append(f'<text x="{WIDTH - RIGHT + 10}" y="{TOP + 16 * index}" font-size="12" fill="{colour}">{lang}</text>')
    body = "\n".join(parts)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {HEIGHT}" font-family="sans-serif" '
            f'style="background:#fff">\n{body}\n</svg>\n')


def table(found, measure):
    """Markdown: one row per run, one column per language, plus the total."""
    langs = sorted({lang for _, lang in found})
    engines = sorted({(p["date"], e, p["tag"]) for (e, _), p in found.items()})
    rows = ["| Run | Commit date | " + " | ".join(langs) + " |", "|---|---|" + "---:|" * len(langs)]
    for date, engine, tag in engines:
        rows.append(f"| {label(engine, tag)} | {date[:10]} | "
                    + " | ".join(str(found[(engine, lang)][measure]) for lang in langs) + " |")
    return rows


def render(rows, out, generator):
    """Write CSVs, SVGs and the Markdown report."""
    grouped = runs(rows)
    repos, charted = anchor(grouped)
    found = points(charted, repos)
    write_csv(rows, found, out)
    skipped = sorted(set(grouped) - set(charted))
    lines = ["# Corpus cost timeline by language", "",
             f"Generated by `{generator}` from {len(rows)} scans already recorded by the corpus tooling "
             "(committed `corpus/history/runs/` scorecards and `scripts/compare-versions.sh` timing files). "
             "Nothing was re-run. X = engine commit date.", "",
             f"Every point covers the same {len(repos)} repositories (the earliest run's set): "
             + ", ".join(sorted(repos)) + ". Wall and CPU are summed per language; memory is the largest scan.", "",
             "Not charted (missing anchor repositories): "
             + (", ".join(f"`{e}` ({len(grouped[e])} repos)" for e in skipped) or "none") + ".", "",
             "Raw data: [corpus-timeline-scans.csv](corpus-timeline-scans.csv) (every recorded scan), "
             "[corpus-timeline.csv](corpus-timeline.csv) (charted points).", ""]
    for measure, title, svg in MEASURES:
        (out / svg).write_text(chart(found, measure, title))
        lines += [f"## {title}", "", f"![{title}]({svg})", "", *table(found, measure), ""]
    (out / "corpus-timeline.md").write_text("\n".join(lines))
