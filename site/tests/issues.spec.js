import { expect, fetchIssuesReport, test } from "./helpers/issues.js";
import { expectNoHorizontalOverflow } from "./helpers/layout.js";
import { contrastRatio, READABLE_CONTRAST } from "./helpers/contrast.js";

const DOCS_LINK_COUNT = 13;
const PHONE_VIEWPORT = { width: 390, height: 844 };
const DESKTOP_VIEWPORT = { width: 1440, height: 900 };
const DOCS_CLUSTER_PANEL_ROUTE = "/docs/vscode-cluster-panel/";
const RETIRED_OSPREY_DOC_LINK = 'a[href$="/docs/osprey/"]';

/** The docs sidebar: every documented page linked once, and never the retired Osprey page. */
async function expectDocsNavLinks(page) {
  const docsNav = page.locator(".docs-sidebar__nav");
  await expect(docsNav.locator("a")).toHaveCount(DOCS_LINK_COUNT);
  await expect(docsNav.locator(RETIRED_OSPREY_DOC_LINK)).toHaveCount(0);
  return docsNav;
}

/** The page's total height stays within a viewport of `height`. */
async function expectPageFitsViewportHeight(page, height) {
  expect(await page.evaluate(() => document.documentElement.scrollHeight)).toBeLessThanOrEqual(height);
}

/** A box starts exactly where the sidebar ends. */
function expectRightOfSidebar(box, sidebarBox) {
  expect(box.x).toBeCloseTo(sidebarBox.x + sidebarBox.width, 0);
}

/** A box starts exactly where the header ends. */
function expectBelowHeader(box, headerBox) {
  expect(box.y).toBeCloseTo(headerBox.y + headerBox.height, 0);
}

/** The page at desktop width, reloaded, with the bounding box of each selector measured. */
async function desktopBoxes(page, selectors) {
  await page.setViewportSize(DESKTOP_VIEWPORT);
  await page.reload();
  const boxes = {};
  for (const [name, selector] of Object.entries(selectors)) {
    boxes[name] = await page.locator(selector).boundingBox();
  }
  return boxes;
}

// The org-level Priority field options and lane labels — see scripts/issues/rules.py.
const PRIORITY_LADDER = ["showstopper", "critical", "normal", "low", "unset"];
const LANE_LABEL_PREFIX = "lane/";
const UNASSIGNED_LANE = "unassigned";

/** Opens an issue atlas route and waits until the visible-count banner renders. */
async function openIssueView(page, route) {
  await page.goto(route);
  await expect(page.locator("[data-visible-count]")).toContainText("Showing");
}

/** Asserts the main pane occupies the remaining desktop width beside `sidebar` and height below `header`. */
function expectFillsDesktopPane(pane, sidebar, header) {
  expectRightOfSidebar(pane, sidebar);
  expect(pane.width).toBeCloseTo(DESKTOP_VIEWPORT.width - sidebar.width, 0);
  expect(pane.height).toBeCloseTo(DESKTOP_VIEWPORT.height - header.height, 0);
}

/** Asserts every populated entry in `groups` renders one container and matching label text. */
async function expectPopulatedGroups(page, groups, containerSelector, labelSelector) {
  const populated = groups.filter((entry) => entry.count > 0);
  await expect(page.locator(containerSelector)).toHaveCount(populated.length);
  await expect(page.locator(labelSelector)).toHaveText(populated.map((entry) => entry.name));
  return populated;
}

/** Drags the mouse across `box` between two fractional `(fx, fy)` coordinates. */
async function dragBox(page, box, [fromX, fromY], [toX, toY]) {
  await page.mouse.move(box.x + box.width * fromX, box.y + box.height * fromY);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * toX, box.y + box.height * toY);
  await page.mouse.up();
}

test.describe("documentation navigation", () => {
  test("keeps releases and issue tools inside the docs menu", async ({ page }) => {
    await page.goto(DOCS_CLUSTER_PANEL_ROUTE);

    const headerNav = page.locator(".site-header .nav-links");
    for (const name of ["Issue graph", "Releases"]) {
      await expect(headerNav.getByRole("link", { name, exact: true })).toHaveCount(0);
    }

    const docsNav = await expectDocsNavLinks(page);
    await expect(page.locator(".docs-sidebar").getByText("The Manuscript", { exact: true })).toHaveCount(0);
    await expect(page.locator(".docs-sidebar").getByText(/Live duplicate-code analysis/)).toHaveCount(0);
    await expect(docsNav.locator("details.docs-nav-group")).toHaveCount(4);
    await expect(
      docsNav.locator('[data-docs-group="guides"]'),
    ).toHaveAttribute("open", "");
    const referenceGroup = docsNav.locator('[data-docs-group="reference"]');
    await expect(referenceGroup.locator('a[href="/releases/"]')).toContainText("Releases");
    const trustGroup = docsNav.locator('[data-docs-group="trust"]');
    await expect(trustGroup.locator('a[href="/issues/"]')).toContainText("Issue graph");
    await expect(trustGroup.locator('a[href="/issues/planner/"]')).toContainText("Issue planner");
    await expect(trustGroup.locator('a[href="/issues/statistics/"]')).toHaveCount(0);
  });

  test("rotates the accordion chevron when sections expand or collapse", async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto(DOCS_CLUSTER_PANEL_ROUTE);
    const start = page.locator('[data-docs-group="start"]');
    const guides = page.locator('[data-docs-group="guides"]');
    const indicator = (locator) =>
      locator.locator("summary").evaluate((element) => {
        const style = getComputedStyle(element, "::after");
        return {
          content: style.content.replaceAll('"', ""),
          borderRightWidth: style.borderRightWidth,
          borderBottomWidth: style.borderBottomWidth,
          transform: style.transform,
        };
      });

    const open = await indicator(guides);
    expect(open).toEqual({
      content: "›",
      borderRightWidth: "0px",
      borderBottomWidth: "0px",
      transform: "matrix(0, 1, -1, 0, 0, 0)",
    });
    expect(await indicator(start)).toEqual(open);
    await start.locator("summary").click();
    await expect.poll(() => indicator(start)).toEqual({ ...open, transform: "none" });
    await start.locator("summary").click();
    await expect.poll(() => indicator(start)).toEqual(open);
  });

  test("localizes the grouped documentation navigation", async ({ page }) => {
    await page.setViewportSize(PHONE_VIEWPORT);
    await page.goto("/zh/docs/");

    const docsNav = await expectDocsNavLinks(page);
    await expect(docsNav.locator("summary")).toHaveText([
      "入门",
      "使用指南",
      "参考",
      "原理与透明度",
    ]);
    await expect(docsNav.locator('a[href="/zh/releases/"]')).toContainText("发布");
    await expect(docsNav.locator('a[href="/issues/"]')).toContainText("交互式图谱");
    await expect(docsNav.locator('a[href="/issues/planner/"]')).toContainText("问题规划器");
    await page.getByRole("button", { name: "切换菜单" }).click();
    await expect(page.locator("body")).toHaveClass(/is-docs/);
    await expect(page.locator(".docs-sidebar")).toHaveClass(/open/);
    await expect(page.locator(".site-header .nav-links")).toBeHidden();
  });

  test("expands grouped docs navigation without overflowing a phone", async ({ page }) => {
    await page.setViewportSize(PHONE_VIEWPORT);
    await page.goto(DOCS_CLUSTER_PANEL_ROUTE);
    await page.getByRole("button", { name: "Toggle menu" }).click();

    const sidebar = page.locator(".docs-sidebar");
    await expect(sidebar).toHaveClass(/open/);
    const trustGroup = sidebar.locator('[data-docs-group="trust"]');
    await expect(trustGroup).toHaveAttribute("open", "");
    await trustGroup.locator("summary").click();
    await expect(trustGroup).not.toHaveAttribute("open", "");
    await trustGroup.locator("summary").click();
    await expect(trustGroup).toHaveAttribute("open", "");

    const summaryHeight = await trustGroup
      .locator("summary")
      .evaluate((element) => element.getBoundingClientRect().height);
    expect(summaryHeight).toBeGreaterThanOrEqual(44);
    await expectNoHorizontalOverflow(page);

    await trustGroup.locator('a[href="/issues/"]').click();
    await expect(page).toHaveURL(/\/issues\/$/);
  });

  test("gives every issue document the same docs sidebar beside the workspace", async ({ page }) => {
    for (const path of ["/issues/", "/issues/planner/"]) {
      await page.goto(path);
      await expect(page.locator("body")).toHaveClass(/is-docs/);
      await expect(page.locator(".docs-sidebar__nav a")).toHaveCount(DOCS_LINK_COUNT);
      await expect(page.locator(".docs-sidebar__nav")).toBeVisible();
      const sidebar = await page.locator(".docs-sidebar").boundingBox();
      const workspace = await page.locator(".docs-workspace").boundingBox();
      expect(workspace.x, "the workspace sits to the right of the sidebar").toBeGreaterThanOrEqual(sidebar.x + sidebar.width);
    }
  });

  test("redirects the retired statistics route into the planner tab", async ({ page }) => {
    await page.goto("/issues/statistics/");
    await expect(page).toHaveURL(/\/issues\/planner\/\?view=statistics$/);
    await expect(page.getByRole("tab", { name: "Statistics" })).toHaveAttribute("aria-selected", "true");
  });
});

test.describe("issue atlas", () => {
  test.beforeEach(({ page }) => openIssueView(page, "/issues/"));

  test("renders the relationship graph without dashboard content", async ({ page }) => {
    const report = await fetchIssuesReport(page);
    await expect(page.locator(".graph-node")).toHaveCount(report.issues.length);
    await expectPopulatedGroups(page, report.workstreams, ".graph-halo", ".graph-cluster-label");
    await expect(page.locator(".graph-edge")).toHaveCount(report.relationships.length);
    expect(await page.locator(".graph-edge--blocks").count()).toBeGreaterThan(0);
    expect(await page.locator(".graph-edge--sub_issue").count()).toBeGreaterThan(0);
    await expect(page.locator(".graph-edge--blocks").first()).toHaveAttribute("marker-end", "url(#arrow-blocks)");
    await expect(page.locator(".graph-legend")).toContainText("Blocks →");
    await expect(page.locator(".graph-legend")).toContainText("Parent → sub-issue");
    await expect(page.locator(".atlas-hero")).toHaveCount(0);
    await expect(page.locator(".atlas-summary")).toHaveCount(0);
    await expect(page.locator(".verification-note")).toHaveCount(0);
    await expect(page.locator(".view-tabs")).toHaveCount(0);
    await expect(page.locator(".atlas-method")).toHaveCount(0);
    await expect(page.locator(".docs-sidebar")).toBeVisible();
  });

  test("fills the viewport below the header with no content above the graph", async ({ page }) => {
    const { header, sidebar, visualizer, stage, canvas } = await desktopBoxes(page, {
      header: ".site-header", sidebar: ".docs-sidebar", visualizer: ".issue-atlas--graph",
      stage: ".atlas-stage", canvas: ".network-canvas",
    });

    expectFillsDesktopPane(visualizer, sidebar, header);
    expectBelowHeader(visualizer, header);
    expect(stage.y).toBeCloseTo(visualizer.y, 0);
    expect(canvas.width).toBeCloseTo(visualizer.width, 0);
    await expectPageFitsViewportHeight(page, DESKTOP_VIEWPORT.height);
  });

  test("cannot switch the graph-only page to a dashboard view", async ({ page }) => {
    await page.goto("/issues/?view=queue");
    await expect(page.locator(".network-svg")).toBeVisible();
    await expect(page.locator("[data-view-panel=queue]")).toHaveCount(0);
    await expect(page).not.toHaveURL(/view=queue/);
  });

  test("zooms the graph and opens useful issue detail", async ({ page }) => {
    const viewport = page.locator(".graph-viewport");
    await expect(viewport).toHaveAttribute("data-zoom", "1");
    await page.getByRole("button", { name: "Zoom in" }).click();
    await expect(viewport).not.toHaveAttribute("data-zoom", "1");
    const zoomedIn = Number(await viewport.getAttribute("data-zoom"));
    await page.getByRole("button", { name: "Zoom out" }).click();
    expect(Number(await viewport.getAttribute("data-zoom"))).toBeLessThan(zoomedIn);
    await page.getByRole("button", { name: "Reset graph position" }).click();
    await expect(viewport).toHaveAttribute("data-zoom", "1.00");
    const transform = await viewport.getAttribute("transform");
    const canvas = page.locator(".network-canvas");
    await canvas.scrollIntoViewIfNeeded();
    const box = await canvas.boundingBox();
    await dragBox(page, box, [0.5, 0.5], [0.45, 0.45]);
    await expect(viewport).not.toHaveAttribute("transform", transform);
    const selectedNode = page.locator(".graph-node").first();
    await selectedNode.click();
    const drawer = page.locator("[data-issue-drawer]");
    await expect(drawer).toHaveAttribute("role", "dialog");
    await expect(drawer).toHaveAttribute("aria-hidden", "false");
    await expect(drawer).not.toHaveAttribute("inert", "");
    const issueLink = page.getByRole("link", { name: /Open the full issue on GitHub/ });
    const closeDrawer = page.getByRole("button", { name: "Close issue details" });
    await expect(issueLink).toBeVisible();
    await issueLink.focus();
    await issueLink.press("Tab");
    await expect(closeDrawer).toBeFocused();
    await closeDrawer.click();
    await expect(drawer).toHaveAttribute("aria-hidden", "true");
    await expect(drawer).toHaveAttribute("inert", "");
    await expect(selectedNode).toBeFocused();
  });

  test("keeps fixed-on-main text off nodes and in the hover bubble", async ({ page }) => {
    const fixedIssues = await page.evaluate(async () => {
      const response = await fetch("/assets/data/issues.json");
      const report = await response.json();
      return report.issues.flatMap((issue) => {
        const label = issue.labels.find((candidate) => candidate.name === "fixed-on-main");
        return label ? [{ number: issue.number, color: `#${label.color}`, description: label.description }] : [];
      });
    });

    expect(fixedIssues.length).toBeGreaterThan(0);
    const fixedNodes = page.locator(".graph-node--fixed-on-main");
    await expect(fixedNodes).toHaveCount(fixedIssues.length);
    await expect(page.locator(".graph-node__status")).toHaveCount(0);
    for (const issue of fixedIssues) {
      const node = page.locator(`.graph-node[data-issue="${issue.number}"]`);
      await expect(node).toHaveClass(/graph-node--fixed-on-main/);
      expect(
        await node.evaluate((element) =>
          element.style.getPropertyValue("--fixed-on-main-color"),
        ),
      ).toBe(issue.color);
    }
    expect(
      await fixedNodes
        .first()
        .locator(".graph-node__dot")
        .evaluate((element) => getComputedStyle(element).filter),
    ).not.toBe("none");
    await fixedNodes.first().hover();
    await expect(page.locator(".graph-tooltip")).toHaveClass(/is-visible/);
    const fixedChip = page.locator(".graph-tooltip__labels .label-chip").filter({ hasText: "fixed-on-main" });
    await expect(fixedChip).toBeVisible();
    await expect(fixedChip).toHaveAttribute("title", fixedIssues[0].description);
  });

  test("keeps assignee avatars off nodes and in the hover bubble", async ({ page }) => {
    const assignedIssues = await page.evaluate(async () => {
      const response = await fetch("/assets/data/issues.json");
      const report = await response.json();
      return report.issues.flatMap((issue) => {
        const assignee = issue.assignees.find((candidate) => candidate.avatar);
        return assignee
          ? [{ number: issue.number, login: assignee.login, avatar: assignee.avatar }]
          : [];
      });
    });

    expect(assignedIssues.length).toBeGreaterThan(0);
    await expect(page.locator(".graph-node__assignee, .graph-node image")).toHaveCount(0);
    const assigned = assignedIssues[0];
    const node = page.locator(`.graph-node[data-issue="${assigned.number}"]`);
    await expect(node).toHaveAttribute("aria-label", new RegExp(assigned.login));
    await node.hover();
    await expect(page.locator(".graph-tooltip__assignee")).toContainText(`@${assigned.login}`);
    await expect(page.locator(".graph-tooltip__assignee img")).toHaveAttribute("src", assigned.avatar);
  });

  test("keeps the hover bubble inside the graph at every edge", async ({ page }) => {
    await page.setViewportSize(PHONE_VIEWPORT);
    await page.reload();
    const canvas = page.locator(".network-canvas");
    const bounds = await canvas.boundingBox();
    await page.locator(".graph-node").first().dispatchEvent("pointerenter", {
      pointerType: "mouse",
      clientX: bounds.x + bounds.width - 1,
      clientY: bounds.y + bounds.height - 1,
    });
    const escapes = await page.locator(".graph-tooltip").evaluate((tooltip) => {
      const tip = tooltip.getBoundingClientRect();
      const graph = tooltip.parentElement.getBoundingClientRect();
      return { left: tip.left < graph.left, right: tip.right > graph.right, top: tip.top < graph.top, bottom: tip.bottom > graph.bottom };
    });
    expect(escapes).toEqual({ left: false, right: false, top: false, bottom: false });
  });

  test("filters fixed-on-main into the release verification queue", async ({ page }) => {
    await page.locator(".graph-filter-panel summary").click();
    await page.selectOption('select[name="label"]', "fixed-on-main");
    await expect(page.locator("[data-visible-count]")).toContainText(/Showing \d+ of \d+ issues/);
    const nodes = page.locator(".graph-node");
    expect(await nodes.count()).toBeGreaterThan(0);
    await expect(nodes.first()).toHaveClass(/graph-node--verify/);
    const number = Number(await nodes.first().getAttribute("data-issue"));
    await nodes.first().click();
    const report = await page.evaluate(async () => (await fetch("/assets/data/issues.json")).json());
    const issue = report.issues.find((candidate) => candidate.number === number);
    const priority = report.priorities.find((candidate) => candidate.id === issue.priority);
    await expect(page.locator(".drawer-kicker")).toContainText("verify next release");
    await expect(page.locator(".drawer-priority")).toContainText(priority.name);
    await expect(page.locator(".drawer-priority")).toContainText(priority.description);
  });

  test("searches by issue number without losing context", async ({ page }) => {
    const issueNumber = await page.locator(".graph-node").first().getAttribute("data-issue");
    await page.locator(".graph-filter-panel summary").click();
    await page.locator('input[name="search"]').fill(`#${issueNumber}`);
    await expect(page.locator(".graph-node")).toHaveCount(1);
    await expect(page.locator("[data-visible-count]")).toContainText("Showing 1 of");
  });

  test("keeps the primary experience usable on a phone", async ({ page }) => {
    await page.setViewportSize(PHONE_VIEWPORT);
    await page.reload();
    await expect(page.locator(".network-svg")).toBeVisible();
    await expect(page.locator(".atlas-hero")).toHaveCount(0);
    const canvas = page.locator(".network-canvas");
    const canvasBox = await canvas.boundingBox();
    expect(canvasBox.y).toBeLessThan(844);
    expect(canvasBox.height).toBeGreaterThanOrEqual(300);
    for (const button of await page.locator(".network-tool").all()) {
      const box = await button.boundingBox();
      expect(box.width).toBeGreaterThanOrEqual(44);
      expect(box.height).toBeGreaterThanOrEqual(44);
    }
    await page.locator(".graph-node").first().click();
    const closeBox = await page
      .getByRole("button", { name: "Close issue details" })
      .boundingBox();
    expect(closeBox.width).toBeGreaterThanOrEqual(44);
    expect(closeBox.height).toBeGreaterThanOrEqual(44);
    await expectNoHorizontalOverflow(page);
  });
});

test.describe("issue planner document", () => {
  test.beforeEach(({ page }) => openIssueView(page, "/issues/planner/"));

  test("fills the remaining viewport with exactly one active planner tab", async ({ page }) => {
    const { header, sidebar, workspace, app, tabs, stage, panel } = await desktopBoxes(page, {
      header: ".site-header", sidebar: ".docs-sidebar", workspace: ".docs-workspace",
      app: ".atlas-app--planner", tabs: ".view-tabs", stage: ".atlas-stage", panel: "[data-view-panel]",
    });

    expectFillsDesktopPane(workspace, sidebar, header);
    expect(app.width).toBeCloseTo(workspace.width, 0);
    expect(app.height).toBeCloseTo(workspace.height, 0);
    expect(panel.width).toBeCloseTo(stage.width, 0);
    expect(panel.height).toBeCloseTo(stage.height, 0);
    expect(tabs.width).toBeLessThan(workspace.width * 0.6);
    await expect(page.locator(".view-tab")).toHaveText(["Priority", "Queue", "Statistics", "Runway"]);
    expect(await page.locator(".view-tab").evaluateAll((tabs) => tabs.map((tab) => tab.getAttribute("aria-controls")))).toEqual([
      "panel-board", "panel-queue", "panel-statistics", "panel-runway",
    ]);
    await expect(page.locator("[data-view-panel]")).toHaveCount(1);
    await expect(page.getByRole("tab", { name: "Priority", exact: true })).toHaveAttribute("aria-selected", "true");
    await expect(page.locator("[data-view-panel=board]")).toHaveAttribute("aria-labelledby", "tab-board");
    await expect(page).not.toHaveURL(/view=/);
    await expectPageFitsViewportHeight(page, DESKTOP_VIEWPORT.height);
  });

  test("supports keyboard navigation across tabs in visual order", async ({ page }) => {
    const priority = page.getByRole("tab", { name: "Priority", exact: true });
    await priority.focus();
    await priority.press("ArrowRight");
    await expect(page.getByRole("tab", { name: "Queue", exact: true })).toBeFocused();
    await expect(page.locator("[data-view-panel=queue]")).toBeVisible();
    await page.getByRole("tab", { name: "Queue", exact: true }).press("End");
    await expect(page.getByRole("tab", { name: "Runway" })).toBeFocused();
    await expect(page.locator("[data-view-panel=runway]")).toBeVisible();
    await page.getByRole("tab", { name: "Runway" }).press("Home");
    await expect(priority).toBeFocused();
    await expect(page.locator("[data-view-panel=board]")).toBeVisible();
  });

  test("switches between priority, queue, statistics, and runway", async ({ page }) => {
    await expect(page.locator("[data-view-panel=board] .board-lane").first()).toBeVisible();
    await page.getByRole("tab", { name: "Queue", exact: true }).click();
    await expect(page.locator("[data-view-panel=queue] tbody tr").first()).toBeVisible();
    await expect(page.locator("[data-view-panel]")).toHaveCount(1);
    await expect(page).toHaveURL(/view=queue/);
    await page.getByRole("tab", { name: "Statistics" }).click();
    await expect(page.locator("[data-view-panel=statistics]")).toBeVisible();
    await page.getByRole("tab", { name: "Runway" }).click();
    await expect(page.locator("[data-view-panel=runway] .runway-bar").first()).toBeVisible();
    await expect(page.locator("[data-view-panel]")).toHaveCount(1);
  });

  test("boards issues by the GitHub Priority field, showstoppers first", async ({ page }) => {
    const report = await fetchIssuesReport(page);

    expect(report.priorities.map((priority) => priority.id)).toEqual(PRIORITY_LADDER);
    expect(report.priorities.map((priority) => priority.rank)).toEqual([1, 2, 3, 4, 5]);
    expect(report.issues.every((issue) => PRIORITY_LADDER.includes(issue.priority))).toBe(true);
    const populated = await expectPopulatedGroups(page, report.priorities, ".board-lane", ".board-lane h3");
    await expect(page.locator(".board-lane").first()).toHaveAttribute("data-priority", populated[0].id);
    await expect(page.locator(".board-lane__order").first()).toContainText(String(populated[0].rank).padStart(2, "0"));
  });

  test("lanes every issue by its lane/* label", async ({ page }) => {
    const report = await fetchIssuesReport(page);

    expect(report.workstreams.map((stream) => stream.id)).toContain(UNASSIGNED_LANE);
    for (const issue of report.issues) {
      const lane = issue.labels.map((label) => label.name).find((name) => name.startsWith(LANE_LABEL_PREFIX));
      expect(issue.workstream).toBe(lane ? lane.slice(LANE_LABEL_PREFIX.length) : UNASSIGNED_LANE);
    }
  });

  test("renders GitHub label colors with readable text", async ({ page }) => {
    const chips = page.locator(".priority-board .label-chip");
    expect(await chips.count()).toBeGreaterThan(0);
    for (const chip of await chips.all()) {
      expect(await contrastRatio(chip)).toBeGreaterThanOrEqual(READABLE_CONTRAST);
    }
  });

  test("keeps every priority card inside its own lane", async ({ page }) => {
    await page.setViewportSize(DESKTOP_VIEWPORT);
    await page.reload();
    const violations = await page.locator(".board-lane").evaluateAll((lanes) =>
      lanes.flatMap((lane) => {
        const laneBounds = lane.getBoundingClientRect();
        return [...lane.querySelectorAll(".issue-card")].flatMap((card) => {
          const cardBounds = card.getBoundingClientRect();
          const escapes = cardBounds.left < laneBounds.left || cardBounds.right > laneBounds.right;
          return escapes ? [`${card.dataset.issue}: ${cardBounds.left}-${cardBounds.right} outside ${laneBounds.left}-${laneBounds.right}`] : [];
        });
      }),
    );
    expect(violations, violations.join("\n")).toEqual([]);
  });

  test("shows compact filter-aware statistics inside the planner", async ({ page }) => {
    const report = await page.evaluate(async () => (await fetch("/assets/data/issues.json")).json());
    await page.getByRole("tab", { name: "Statistics" }).click();
    await expect(page.getByRole("heading", { name: "Issue statistics" })).toBeVisible();
    await expect(page.locator(".summary-card")).toHaveCount(5);
    await expect(page.locator("[data-summary=open]")).toHaveText(String(report.summary.open));
    await expect(page.getByText("“fixed-on-main” is a verification state, not done.")).toBeVisible();
    await expect(page.locator(".verification-note")).toContainText("best of our knowledge");
    await expect(page.locator(".statistics-source")).toContainText("No AI enrichment");
    for (const card of await page.locator(".summary-card").all()) {
      expect((await card.boundingBox()).height).toBeLessThan(200);
    }
    await page.selectOption('select[name="label"]', "fixed-on-main");
    await expect(page.locator("[data-summary=open]")).toHaveText(String(report.summary.verify));
    await expect(page.locator("[data-summary=verify]")).toHaveText(String(report.summary.verify));
  });

  test("labels the runway as indicative and shows no schedule dates", async ({ page }) => {
    await page.getByRole("tab", { name: "Runway" }).click();
    await expect(page.locator(".runway-notice")).toContainText(
      "Indicative only — not a schedule",
    );
    await expect(page.locator(".runway-step")).not.toHaveCount(0);
    await expect(page.locator(".runway-week")).toHaveCount(0);
    await expect(page.locator("[data-generated-date]")).toHaveCount(0);

    const runwayText = await page.locator("[data-view-panel=runway]").innerText();
    expect(runwayText).not.toMatch(
      /\b(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)\b/,
    );
    expect(runwayText).not.toMatch(/\b20\d{2}-\d{2}-\d{2}\b/);

    await page.locator("[data-view-panel=runway] .runway-bar").first().click();
    await expect(page.locator("[data-issue-drawer]")).toHaveClass(/is-open/);
    await expect(
      page.locator("[data-issue-drawer] .drawer-fact").filter({ hasText: "Updated" }),
    ).toHaveCount(0);
    await page.getByRole("button", { name: "Close issue details" }).click();

    await page.getByRole("tab", { name: "Queue", exact: true }).click();
    await expect(page.getByRole("columnheader", { name: "Updated" })).toHaveCount(0);
  });

  test("keeps every planner tab usable on a phone", async ({ page }) => {
    await page.setViewportSize(PHONE_VIEWPORT);
    await page.reload();
    for (const view of ["Priority", "Queue", "Statistics", "Runway"]) {
      await page.getByRole("tab", { name: view }).click();
      await expect(page.locator("[data-view-panel]")).toHaveCount(1);
      await expectNoHorizontalOverflow(page);
    }
  });
});
