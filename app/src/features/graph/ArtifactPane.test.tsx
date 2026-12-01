// @vitest-environment jsdom

/**
 * The artifact picker groups the branches of one artifact under its name and
 * names each branch, so two branches of one artifact never read as two
 * look-alike rows. A pick switches the graph to that exact artifact and branch.
 */

import type {
  ArtifactRef,
  ArtifactSummary,
  GraphView,
  HyllaClient,
  Scope,
} from "@/lib/hylla";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactPane from "./ArtifactPane";
import { useGraphStore } from "./store";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const MAIN: ArtifactRef = { artifact_id: "hylla", branch: "main" };
const FEATURE: ArtifactRef = { artifact_id: "hylla", branch: "feature/panes" };
const OTHER: ArtifactRef = { artifact_id: "other", branch: "main" };

function summary(ref: ArtifactRef, name: string): ArtifactSummary {
  return {
    artifact: ref,
    meta: { display_name: name, latest_version: 1000000 },
  };
}

/** A client that lists `listed` and records the scope of every view read. */
function clientOf(listed: ArtifactSummary[]): {
  client: HyllaClient;
  viewed: Scope[];
} {
  const viewed: Scope[] = [];
  const client = {
    listArtifacts: () => Promise.resolve(listed),
    graphStats: () => Promise.resolve({ node_count: 1, edge_count: 0 }),
    enrichmentCoverage: () => Promise.resolve({ coverage_ratio: 1 }),
    graphView: (query: { scope: Scope }) => {
      viewed.push(query.scope);
      return Promise.resolve({ nodes: [], edges: [] } as unknown as GraphView);
    },
    graphHead: () =>
      Promise.resolve({ node_count: 0, edge_count: 0, max_snapshot: 1 }),
  } as unknown as HyllaClient;
  return { client, viewed };
}

async function renderPane(listed: ArtifactSummary[]) {
  const made = clientOf(listed);
  await act(async () => {
    render(<ArtifactPane client={made.client} />);
  });
  return made;
}

beforeEach(() => {
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    },
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useGraphStore.setState({
    scope: null,
    head: null,
    view: null,
    status: "idle",
  });
});

describe("the artifact picker's branches", () => {
  it("shows two branches of one artifact as one group with two named rows", async () => {
    await renderPane([
      summary(MAIN, "Hylla"),
      summary(OTHER, "Other"),
      summary(FEATURE, "Hylla"),
    ]);
    const group = screen.getByRole("list", { name: "Hylla" });
    const rows = within(group).getAllByRole("button");
    expect(rows).toHaveLength(2);
    expect(rows[0]?.textContent).toContain("main");
    expect(rows[1]?.textContent).toContain("feature/panes");
    // The artifact's name is said once, by the group, not on every row.
    expect(screen.getAllByText("Hylla")).toHaveLength(1);
    // The other artifact keeps its own group of one.
    const other = screen.getByRole("list", { name: "Other" });
    expect(within(other).getAllByRole("button")).toHaveLength(1);
  });

  it("switches the scope to the branch that was clicked", async () => {
    const { viewed } = await renderPane([
      summary(MAIN, "Hylla"),
      summary(FEATURE, "Hylla"),
    ]);
    const group = screen.getByRole("list", { name: "Hylla" });
    const feature = within(group).getByRole("button", {
      name: /feature\/panes/,
    });
    await act(async () => {
      fireEvent.click(feature);
    });
    expect(viewed).toEqual([{ Artifact: FEATURE }]);
    expect(useGraphStore.getState().scope).toEqual({ Artifact: FEATURE });
    expect(feature.getAttribute("aria-pressed")).toBe("true");
    const main = within(group).getByRole("button", { name: /main/ });
    expect(main.getAttribute("aria-pressed")).toBe("false");
  });

  it("names the branch of an artifact that has only one", async () => {
    await renderPane([summary(OTHER, "Other")]);
    const row = screen.getByTestId("artifact-row-other");
    expect(row.textContent).toContain("Other");
    expect(
      within(row).getByTestId("artifact-row-other-branch").textContent,
    ).toBe("main");
  });
});
