// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import type { ArtifactRef, GraphStats } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactPane from "./ArtifactPane";
import { useGraphStore } from "./store";

const artifact: ArtifactRef = { artifact_id: "reader-errors", branch: "main" };
const stats: GraphStats = {
  node_count: 3,
  edge_count: 2,
  nodes_by_kind: { "code.Function": 3 },
  edges_by_kind: { calls: 2 },
  edges_by_confidence_tier: {},
};
const coverage = { total_nodes: 3, summarized_nodes: 1, coverage_ratio: 1 / 3 };

// Visibility is a browser boundary; the picker, hook, client and transport stay real.
const visible = new Set<Element>();
let intersect:
  | ((entries: Partial<IntersectionObserverEntry>[]) => void)
  | undefined;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(callback: typeof intersect) {
        intersect = callback;
      }
      observe(element: Element) {
        visible.add(element);
      }
      unobserve(element: Element) {
        visible.delete(element);
      }
      disconnect() {
        visible.clear();
      }
    },
  );
  useGraphStore.setState({ status: "ready", scope: { Artifact: artifact } });
});

afterEach(() => {
  cleanup();
  clearMocks();
  visible.clear();
  intersect = undefined;
  useGraphStore.setState({ status: "idle", scope: null });
  delete (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
  vi.unstubAllGlobals();
});

async function openPicker(reject?: "stats" | "coverage") {
  const message = `Graph reader busy: ${reject ?? "none"}. Try again when the current read ends.`;
  const { client, calls } = desktop({
    hylla_list_artifacts: () => [
      { artifact, meta: { display_name: "Reader errors", latest_version: 1 } },
    ],
    hylla_graph_stats: () => {
      if (reject === "stats") throw { error: message };
      return stats;
    },
    hylla_enrichment_coverage: () => {
      if (reject === "coverage") throw { error: message };
      return coverage;
    },
  });
  await act(async () => {
    render(<ArtifactPane client={client} />);
  });
  expect(screen.getByTestId("artifact-row-reader-errors")).toBeTruthy();
  expect(visible.size).toBe(1);
  await act(async () => {
    intersect?.(
      [...visible].map((target) => ({ target, isIntersecting: true })),
    );
  });
  // These controls distinguish a swallowed rejection from an observer/setup failure.
  expect(calls("hylla_graph_stats")).toEqual([
    { scope: { Artifact: artifact } },
  ]);
  expect(calls("hylla_enrichment_coverage")).toEqual([{ artifact }]);
  return message;
}

describe("artifact picker read failures", () => {
  it("keeps successful raw counts and summary coverage", async () => {
    await openPicker();
    expect(
      screen.getByTestId("artifact-row-reader-errors-counts").textContent,
    ).toBe("raw nodes: 3 · raw edges: 2");
    expect(
      screen.getByTestId("artifact-row-reader-errors-coverage").textContent,
    ).toBe("33%");
    expect(screen.queryAllByRole("alert")).toHaveLength(0);
  });

  it.each([
    "stats",
    "coverage",
  ] as const)("shows the backend refusal when %s is rejected, retaining the successful sibling", async (rejected) => {
    const message = await openPicker(rejected);
    if (rejected === "stats") {
      expect(
        screen.getByTestId("artifact-row-reader-errors-coverage").textContent,
      ).toBe("33%");
    } else {
      expect(
        screen.getByTestId("artifact-row-reader-errors-counts").textContent,
      ).toBe("raw nodes: 3 · raw edges: 2");
    }
    expect(
      screen
        .getAllByRole("alert")
        .some((alert) => alert.textContent?.includes(message)),
    ).toBe(true);
  });
});
