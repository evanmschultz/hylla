// @vitest-environment jsdom

/**
 * A row's counts and coverage that fail to load say so on the row, with the
 * reason, instead of a dash that reads as "not loaded yet".
 */

import type { ArtifactRef, ArtifactSummary, HyllaClient } from "@/lib/hylla";
import { cleanup, render, renderHook, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactPane from "./ArtifactPane";
import { useGraphStore } from "./store";
import { useArtifacts } from "./useArtifacts";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const REF: ArtifactRef = { artifact_id: "hylla", branch: "main" };

function summary(ref: ArtifactRef): ArtifactSummary {
  return {
    artifact: ref,
    meta: { display_name: "Hylla", latest_version: 1000000 },
  };
}

beforeEach(() => {
  // Every row the picker watches is in sight at once.
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(
        private readonly report: (
          entries: { isIntersecting: boolean; target: Element }[],
        ) => void,
      ) {}
      observe(target: Element): void {
        this.report([{ isIntersecting: true, target }]);
      }
      unobserve(): void {}
      disconnect(): void {}
    },
  );
  useGraphStore.setState({ status: "ready" });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useGraphStore.setState({
    scope: null,
    head: null,
    view: null,
    status: "idle",
    picks: 0,
  });
});

describe("a row whose counts or coverage fail to load", () => {
  it("shows the reason of each failed read, and no reason for a read that worked", async () => {
    const cases: {
      name: string;
      stats: () => Promise<unknown>;
      coverage: () => Promise<unknown>;
      counts: string;
      statsError: string | null;
      coverage_text: string;
      coverageError: string | null;
    }[] = [
      {
        name: "both reads work",
        stats: () => Promise.resolve({ node_count: 7, edge_count: 3 }),
        coverage: () => Promise.resolve({ coverage_ratio: 0.5 }),
        counts: "raw nodes: 7 · raw edges: 3",
        statsError: null,
        coverage_text: "50%",
        coverageError: null,
      },
      {
        name: "the counts read fails",
        stats: () => Promise.reject(new Error("stats refused")),
        coverage: () => Promise.resolve({ coverage_ratio: 0.5 }),
        counts: "raw nodes: — · raw edges: —",
        statsError: "Counts failed: stats refused",
        coverage_text: "50%",
        coverageError: null,
      },
      {
        name: "the coverage read fails",
        stats: () => Promise.resolve({ node_count: 7, edge_count: 3 }),
        coverage: () => Promise.reject(new Error("coverage refused")),
        counts: "raw nodes: 7 · raw edges: 3",
        statsError: null,
        coverage_text: "—",
        coverageError: "Coverage failed: coverage refused",
      },
    ];
    for (const c of cases) {
      const client = {
        listArtifacts: () => Promise.resolve([summary(REF)]),
        graphStats: c.stats,
        enrichmentCoverage: c.coverage,
      } as unknown as HyllaClient;
      await act(async () => {
        render(<ArtifactPane client={client} />);
      });
      await act(async () => {});
      expect(
        screen.getByTestId("artifact-row-hylla-counts").textContent,
        c.name,
      ).toBe(c.counts);
      expect(
        screen.queryByTestId("artifact-row-hylla-stats-error")?.textContent ??
          null,
        c.name,
      ).toBe(c.statsError);
      expect(
        screen.getByTestId("artifact-row-hylla-coverage").textContent,
        c.name,
      ).toBe(c.coverage_text);
      expect(
        screen.queryByTestId("artifact-row-hylla-coverage-error")
          ?.textContent ?? null,
        c.name,
      ).toBe(c.coverageError);
      cleanup();
    }
  });

  it("keeps a long reason to two lines, with no title tooltip", async () => {
    const reason = "stats refused: ".concat("x".repeat(2000));
    const client = {
      listArtifacts: () => Promise.resolve([summary(REF)]),
      graphStats: () => Promise.reject(new Error(reason)),
      enrichmentCoverage: () => Promise.reject(new Error(reason)),
    } as unknown as HyllaClient;
    await act(async () => {
      render(<ArtifactPane client={client} />);
    });
    await act(async () => {});
    for (const [id, words] of [
      ["artifact-row-hylla-stats-error", "Counts failed"],
      ["artifact-row-hylla-coverage-error", "Coverage failed"],
    ]) {
      const line = screen.getByTestId(id);
      expect(line.classList.contains("line-clamp-2"), id).toBe(true);
      expect(line.classList.contains("break-words"), id).toBe(true);
      expect(line.hasAttribute("title"), id).toBe(false);
      expect(line.textContent, id).toBe(`${words}: ${reason}`);
    }
  });

  it("forgets an old reason once the row is queued for a new read", async () => {
    let statsCalls = 0;
    const client = {
      listArtifacts: () => Promise.resolve([summary(REF)]),
      graphStats: () => {
        statsCalls += 1;
        // The first read fails; the next runs on and has not ended.
        return statsCalls === 1
          ? Promise.reject(new Error("stats refused"))
          : new Promise(() => {});
      },
      enrichmentCoverage: () =>
        statsCalls === 1
          ? Promise.reject(new Error("coverage refused"))
          : new Promise(() => {}),
    } as unknown as HyllaClient;
    const { result } = renderHook(() => useArtifacts(client));
    await act(async () => {});
    act(() => result.current.requestStats(REF));
    await act(async () => {});
    expect(result.current.rows[0]).toMatchObject({
      statsError: "stats refused",
      coverageError: "coverage refused",
    });
    act(() => result.current.reload([REF]));
    act(() => result.current.requestStats(REF));
    await act(async () => {});
    expect(statsCalls).toBe(2);
    expect(result.current.rows[0]).toMatchObject({
      statsError: null,
      coverageError: null,
    });
  });
});
