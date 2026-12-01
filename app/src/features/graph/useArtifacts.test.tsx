// @vitest-environment jsdom

/**
 * The artifact picker keeps up with the corpus: the list is read again when
 * the app stops waiting for an ingest, when the graph's head moves and when
 * the picker is opened, and the picker never says there are no artifacts
 * beside a drawn graph of one.
 */

import { desktop } from "@/features/kanban/desktop.test-support";
import type { ArtifactRef, ArtifactSummary, HyllaClient } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { act, useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactPane from "./ArtifactPane";
import { GraphShell } from "./GraphBar";
import { graphLayoutFor, useGraphBar } from "./graphLayout";
import { useGraphStore } from "./store";
import { useArtifacts } from "./useArtifacts";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const NARROW = graphLayoutFor(514, 700);
const SEED: ArtifactRef = { artifact_id: "seed", branch: "main" };
const NEW: ArtifactRef = { artifact_id: "grown", branch: "main" };

function summary(ref: ArtifactRef): ArtifactSummary {
  return {
    artifact: ref,
    meta: { display_name: ref.artifact_id, latest_version: 1000000 },
  };
}

/** Reports a run the way the ingest box does. */
function Running({ run }: { run: boolean }): null {
  const { setIngestRun } = useGraphBar();
  useEffect(() => setIngestRun(run), [run, setIngestRun]);
  return null;
}

/** The desktop's artifact list, which a test changes as an ingest would. */
let listed: ArtifactSummary[] = [];

async function renderPicker(run = false) {
  const { client, calls } = desktop({
    hylla_list_artifacts: () => listed,
    hylla_graph_stats: () => ({ node_count: 1, edge_count: 0 }),
    hylla_enrichment_coverage: () => ({ coverage_ratio: 1 }),
  });
  const tree = (now: boolean) => (
    <GraphShell layout={NARROW}>
      <Running run={now} />
      <ArtifactPane client={client} />
    </GraphShell>
  );
  let result: ReturnType<typeof render> | undefined;
  await act(async () => {
    result = render(tree(run));
  });
  const rerun = async (now: boolean): Promise<void> => {
    await act(async () => {
      result?.rerender(tree(now));
    });
  };
  return {
    rerun,
    reads: () => calls("hylla_list_artifacts").length,
    statReads: () => calls("hylla_graph_stats").length,
  };
}

beforeEach(() => {
  listed = [];
  // The picker's lazy stats watch rows as they scroll into sight.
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
  clearMocks();
  vi.unstubAllGlobals();
  useGraphStore.setState({
    scope: null,
    head: null,
    view: null,
    status: "idle",
  });
});

/** An observer that finds every row it watches in sight at once. */
function allInSight(): void {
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
}

describe("the artifact list", () => {
  it("is read again when the picker is opened, so an ingest that outlived the wait shows up", async () => {
    const { reads } = await renderPicker();
    const before = reads();
    listed = [summary(NEW)];
    await act(async () => {
      fireEvent.click(screen.getByTestId("graph-bar-artifacts"));
    });
    expect(reads()).toBe(before + 1);
    expect(screen.getByTestId("artifact-row-grown")).toBeTruthy();
  });

  it("refreshes every row's counts when the whole corpus's head moves", async () => {
    allInSight();
    listed = [summary(SEED), summary(NEW)];
    await act(async () => {
      useGraphStore.setState({ scope: "Corpus", status: "ready" });
    });
    const { statReads } = await renderPicker();
    await act(async () => {});
    const before = statReads();
    expect(before).toBe(2);
    await act(async () => {
      useGraphStore.setState({
        head: { node_count: 9, edge_count: 4, max_snapshot: 2 },
      });
    });
    await act(async () => {});
    expect(statReads()).toBe(before + 2);
  });

  it("is read again when an ingest ends, and shows the new artifact", async () => {
    const { rerun, reads } = await renderPicker(true);
    expect(screen.getByTestId("artifact-pane-empty")).toBeTruthy();
    const before = reads();
    listed = [summary(NEW)];
    await rerun(false);
    expect(reads()).toBe(before + 1);
    expect(screen.getByTestId("artifact-row-grown")).toBeTruthy();
    expect(screen.queryByTestId("artifact-pane-empty")).toBeNull();
  });

  it("is read again whenever the graph's head moves, and only then", async () => {
    const { reads } = await renderPicker();
    const before = reads();
    listed = [summary(SEED)];
    await act(async () => {
      useGraphStore.setState({
        scope: { Artifact: SEED },
        head: { node_count: 5, edge_count: 2, max_snapshot: 1 },
      });
    });
    expect(reads()).toBe(before + 1);
    expect(screen.getByTestId("artifact-row-seed")).toBeTruthy();
    // Nothing else reads it: no poll of its own.
    await act(async () => {
      useGraphStore.setState({ status: "loading" });
    });
    expect(reads()).toBe(before + 1);
  });

  it("never says there are none beside a drawn graph of an artifact", async () => {
    await renderPicker();
    expect(screen.getByTestId("artifact-pane-empty")).toBeTruthy();
    await act(async () => {
      useGraphStore.setState({
        scope: { Artifact: SEED },
        status: "ready",
      });
    });
    expect(screen.queryByTestId("artifact-pane-empty")).toBeNull();
    expect(screen.queryByText(/No artifacts/)).toBeNull();
  });

  it("is read once more when it lacks the artifact the graph draws", async () => {
    const { reads } = await renderPicker();
    const before = reads();
    listed = [summary(SEED)];
    await act(async () => {
      useGraphStore.setState({
        scope: { Artifact: SEED },
        status: "ready",
      });
    });
    expect(reads()).toBe(before + 1);
    expect(screen.getByTestId("artifact-row-seed")).toBeTruthy();
  });
});

describe("a row's stats", () => {
  it("are fetched once for a row still waiting its turn when the list is read again", async () => {
    const A: ArtifactRef = { artifact_id: "a", branch: "main" };
    const B: ArtifactRef = { artifact_id: "b", branch: "main" };
    let finishA = (): void => {};
    const asked: string[] = [];
    const client = {
      listArtifacts: () => Promise.resolve([summary(A), summary(B)]),
      graphStats: (scope: { Artifact: ArtifactRef }) => {
        asked.push(scope.Artifact.artifact_id);
        if (scope.Artifact.artifact_id === "a")
          return new Promise((resolve) => {
            finishA = () => resolve({ node_count: 1, edge_count: 0 });
          });
        return Promise.resolve({ node_count: 2, edge_count: 0 });
      },
      enrichmentCoverage: () => Promise.resolve({ coverage_ratio: 1 }),
    } as unknown as HyllaClient;
    const { result } = renderHook(() => useArtifacts(client));
    await act(async () => {});
    // A takes the one slot; B waits its turn.
    act(() => {
      result.current.requestStats(A);
      result.current.requestStats(B);
    });
    expect(asked).toEqual(["a"]);
    // The list is read again, and B is asked for again while it still waits.
    await act(async () => {
      result.current.reload("all");
    });
    act(() => {
      result.current.requestStats(B);
    });
    await act(async () => {
      finishA();
    });
    await act(async () => {});
    expect(asked.filter((id) => id === "b")).toEqual(["b"]);
  });
});
