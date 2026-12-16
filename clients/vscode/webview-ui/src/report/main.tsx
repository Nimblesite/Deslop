import {
  filteredClusters,
  filters,
  post,
  report,
  scanPresentation,
  selectedClusterId,
  severityByClusterId,
  mountApp,
} from "../store";
import { COLOR, FONT } from "../theme";
import { FilterSelect } from "../components/FilterSelect";
import { MetricHeading } from "../components/MetricHeading";
import { MetricContext } from "../components/MetricContext";
import { ClusterBadge } from "../components/ClusterBadge";
import { LanguageBadge } from "../components/LanguageBadge";
import { ScanStateBanner, ScanStateEmpty } from "../components/ScanStateBanner";
import {
  clusterSlug,
  kindFilterOptions,
  isCloneKindLeftOut,
  kindCountsTowardTotal,
  kindsCountedFirst,
  NOT_COUNTED_MARKER,
  kindTitle,
  isClone,
  INFORMATIONAL_FINDING,
  occurrenceCount,
  SEVERITIES,
  severityLabel,
  type Severity,
} from "../../../src/types/report";

const GRID_DISPLAY = "grid";
const TWELVE_PIXEL_SIZE = "12px";
const LARGE_SPACING = "24px";
const MEDIUM_SPACING = "16px";
const RIGHT_ALIGNMENT = "right";
const MONOSPACE_CLASS = "mono";
const CLUSTER_ROW_CLASS = "report-cluster-row";

// [FACET-REPORT-WEBVIEW] Every option list derives from the shared
// registries (the #170/#198 anti-drift rule): severities from SEVERITIES,
// clone kinds from `kindFilterOptions` over the server's include set —
// excluded kinds stay selectable but greyed ([METRICS-TOTAL-INCLUDE]).
// `null` = no filter on that axis.
const SEVERITY_OPTIONS = [
  { label: "All severities", value: null as Severity | null },
  ...SEVERITIES.map((severity) => ({
    label: severityLabel(severity),
    value: severity as Severity | null,
  })),
];

function ReportApp() {
  const snapshot = report.value;
  const rows = filteredClusters.value;
  const presentation = scanPresentation.value;
  if (!snapshot) return <ScanStateEmpty presentation={presentation} />;
  const kindOptions = kindFilterOptions(snapshot.metrics.total_includes);

  return (
    <main style={{ padding: "24px clamp(16px, 6vw, 32px)" }}>
      <ScanStateBanner presentation={presentation} />
      <header style={{ display: GRID_DISPLAY, gap: MEDIUM_SPACING, paddingBottom: LARGE_SPACING }}>
        <div
          class="label"
          style={{ fontFamily: FONT.mono, color: COLOR.onSurfaceMuted }}
        >
          DESLOP · REPORT · {snapshot.tool_version}
        </div>
        <div
          style={{
            display: GRID_DISPLAY,
            gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 240px), 1fr))",
            alignItems: "baseline",
            gap: LARGE_SPACING,
          }}
        >
          <div>
            <MetricHeading value={snapshot.metrics.duplication_percent} label="duplicated" />
            <MetricContext metrics={snapshot.metrics} />
          </div>
          <div
            style={{
              textAlign: RIGHT_ALIGNMENT,
              fontFamily: FONT.mono,
              fontSize: TWELVE_PIXEL_SIZE,
              minWidth: 0,
            }}
          >
            <div>
              {snapshot.metrics.duplicated_loc}/{snapshot.metrics.analysed_loc} LOC
            </div>
            <div>{snapshot.clusters.length} clusters</div>
            <div>
              cache {snapshot.cache_stats.hits} hit · {snapshot.cache_stats.misses} miss
            </div>
          </div>
        </div>
      </header>

      <section
        style={{
          display: GRID_DISPLAY,
          gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 150px), 1fr))",
          gap: TWELVE_PIXEL_SIZE,
          paddingBottom: MEDIUM_SPACING,
        }}
      >
        {(
          [
            ["severity", SEVERITY_OPTIONS],
            ["kind", kindOptions],
          ] as const
        ).map(([field, options]) => (
          <FilterSelect
            key={field}
            options={options}
            value={filters.value[field]}
            onChange={(value) => {
              filters.value = { ...filters.value, [field]: value };
            }}
          />
        ))}
        <input
          type="text"
          placeholder="path glob (e.g. src/)"
          value={filters.value.pathGlob}
          onInput={(event) => {
            const raw = (event.currentTarget as HTMLInputElement).value;
            filters.value = { ...filters.value, pathGlob: raw };
          }}
        />
        <button onClick={() => post({ kind: "refresh" })} class="primary">
          Refresh
        </button>
      </section>

      {kindsCountedFirst(snapshot.metrics.total_includes).map((kind) => {
        const group = rows.filter((cluster) => cluster.kind === kind);
        if (group.length === 0) return null;
        const excludedKind = !kindCountsTowardTotal(kind, snapshot.metrics.total_includes);
        return <details key={kind} class={excludedKind ? "clone-group clone-group--excluded" : "clone-group"} open={!excludedKind}>
          <summary>{kindTitle(kind)} — {group.length} group(s){excludedKind ? ` — ${NOT_COUNTED_MARKER}` : ""}</summary>
          <ol style={{ margin: 0, padding: 0, listStyle: "none" }}>
        {group.map((cluster, i) => {
          const severity = severityByClusterId.value.get(cluster.id) ?? "hint";
          const slug = clusterSlug(cluster);
          const excluded = isCloneKindLeftOut(cluster.kind, snapshot.metrics.total_includes);
          return (
            <li
              class={excluded ? `${CLUSTER_ROW_CLASS} report-cluster-row--excluded` : CLUSTER_ROW_CLASS}
              key={cluster.id}
              onClick={() => {
                selectedClusterId.value = cluster.id;
                post({ kind: "open/cluster", id: cluster.id });
              }}
              style={{
                padding: "12px 20px",
                background: i % 2 === 0 ? COLOR.surfaceContainerLow : COLOR.surface,
                cursor: "pointer",
              }}
              onMouseEnter={(event) =>
                ((event.currentTarget as HTMLElement).style.background =
                  COLOR.surfaceContainerHighest)
              }
              onMouseLeave={(event) =>
                ((event.currentTarget as HTMLElement).style.background =
                  i % 2 === 0 ? COLOR.surfaceContainerLow : COLOR.surface)
              }
            >
              <ClusterBadge kind={cluster.kind} severity={severity} label={`${slug}`} />
              <div style={{ minWidth: 0 }}>
                <div
                  style={{
                    fontFamily: FONT.ui,
                    fontSize: "14px",
                    display: "flex",
                    alignItems: "center",
                    gap: "8px",
                    flexWrap: "wrap",
                    minWidth: 0,
                  }}
                >
                  <span style={{ fontWeight: 600, overflowWrap: "anywhere" }}>
                    {kindTitle(cluster.kind)}
                  </span>
                  {excluded ? <span>{NOT_COUNTED_MARKER}</span> : null}
                </div>
                <div
                  class={MONOSPACE_CLASS}
                  style={{ color: COLOR.onSurfaceMuted, fontSize: "11px", marginTop: "2px" }}
                >
                  <LanguageBadge path={cluster.occurrences[0]?.path ?? ""} selected={cluster.occurrences[0]?.language} />
                  {cluster.occurrences[0]?.path ?? "?"}
                </div>
              </div>
              <div class={MONOSPACE_CLASS} style={{ fontSize: TWELVE_PIXEL_SIZE, textAlign: RIGHT_ALIGNMENT }}>
                {isClone(cluster) ? `× ${occurrenceCount(cluster)}` : INFORMATIONAL_FINDING}
              </div>
              <div class={MONOSPACE_CLASS} style={{ fontSize: TWELVE_PIXEL_SIZE, textAlign: RIGHT_ALIGNMENT }}>
                {isClone(cluster) ? `mass ${cluster.mass}` : ""}
              </div>
            </li>
          );
        })}
      </ol>
        </details>;
      })}
    </main>
  );
}

mountApp(<ReportApp />);
