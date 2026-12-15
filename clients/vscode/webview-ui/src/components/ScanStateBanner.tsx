// [VSIX-SCAN-STATE] [VSIX-SCAN-STATE-UPDATING] Shared status banner for the
// report and duplication webviews. Renders the label and icon kind produced
// by `scanStatePresentation` without duplicating wording.

import {
  ERROR_STATUS_KIND,
  SYNC_SPIN_ICON_ID,
  UPDATING_ICON_ID,
  type ScanStatePresentation,
} from "../../../src/scanState";
import { COLOR, FONT } from "../theme";

const STATUS_ROLE = "status";
const ALERT_ROLE = "alert";
const UPDATING_GLYPH = "↑";
const ERROR_GLYPH = "✕";
const NO_RESULTS_LABEL = "No duplication detected.";
const EMPTY_PADDING = "24px";

const BANNER_STYLE = {
  display: "flex",
  alignItems: "center",
  gap: "8px",
  padding: "8px 12px",
  marginBottom: "16px",
  borderRadius: "4px",
  background: COLOR.surfaceContainerHigh,
  fontFamily: FONT.mono,
  fontSize: "12px",
};

function StatusIcon({ presentation }: { presentation: ScanStatePresentation }) {
  if (presentation.iconId === SYNC_SPIN_ICON_ID) {
    return <span class="cluster-spinner" aria-hidden="true" />;
  }
  const glyph = presentation.iconId === UPDATING_ICON_ID ? UPDATING_GLYPH : ERROR_GLYPH;
  return (
    <span class="scan-status-icon" aria-hidden="true">
      {glyph}
    </span>
  );
}

/** Renders the shared scan-state row above existing webview content, or null when ready. */
export function ScanStateBanner({
  presentation,
}: {
  presentation: ScanStatePresentation | null;
}) {
  if (!presentation) return null;
  const isError = presentation.kind === ERROR_STATUS_KIND;
  return (
    <div
      class={isError ? "scan-status scan-status--error" : "scan-status"}
      role={isError ? ALERT_ROLE : STATUS_ROLE}
      data-scan-icon={presentation.iconId}
      data-scan-kind={presentation.kind}
      style={{
        ...BANNER_STYLE,
        color: isError ? COLOR.primary : COLOR.onSurfaceMuted,
      }}
    >
      <StatusIcon presentation={presentation} />
      <span>{presentation.label}</span>
    </div>
  );
}

/** Renders the webview's empty shell before any report has arrived. */
export function ScanStateEmpty({
  presentation,
}: {
  presentation: ScanStatePresentation | null;
}) {
  return (
    <main style={{ padding: EMPTY_PADDING }}>
      {presentation ? (
        <ScanStateBanner presentation={presentation} />
      ) : (
        <p style={{ color: COLOR.onSurfaceMuted }}>{NO_RESULTS_LABEL}</p>
      )}
    </main>
  );
}
