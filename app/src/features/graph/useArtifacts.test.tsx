// @vitest-environment jsdom

/**
 * The artifact picker keeps up with the corpus: the list is read again when
 * an ingest ends and when the graph's head moves, and the picker never says
 * there are no artifacts beside a drawn graph of one.
 */

import { desktop } from "@/features/kanban/desktop.test-support";
import type { ArtifactRef, ArtifactSummary } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import { act, useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactPane from "./ArtifactPane";
import { GraphShell } from "./GraphBar";
import { graphLayoutFor, useGraphBar } from "./graphLayout";
import { useGraphStore } from "./store";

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
function Running({ run }: { run: string | null }): null {
  const { setIngestRun } = useGraphBar();
  useEffect(() => setIngestRun(run), [run, setIngestRun]);
  return null;
}

/** The desktop's artifact list, which a test changes as an ingest would. */
let listed: ArtifactSummary[] = [];

async function renderPicker(run: string | null = null) {
  const { client, calls } = desktop({
    hylla_list_artifacts: () => listed,
    hylla_graph_stats: () => ({ node_count: 1, edge_count: 0 }),
    hylla_enrichment_coverage: () => ({ coverage_ratio: 1 }),
  });
  const tree = (now: string | null) => (
    <GraphShell layout={NARROW}>
      <Running run={now} />
      <ArtifactPane client={client} />
    </GraphShell>
  );
  let result: ReturnType<typeof render> | undefined;
  await act(async () => {
    result = render(tree(run));
  });
  const rerun = async (now: string | null): Promise<void> => {
    await act(async () => {
      result?.rerender(tree(now));
    });
  };
  return { rerun, reads: () => calls("hylla_list_artifacts").length };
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

describe("the artifact list", () => {
  it("is read again when an ingest ends, and shows the new artifact", async () => {
    const { rerun, reads } = await renderPicker("running, 2 seconds so far");
    expect(screen.getByTestId("artifact-pane-empty")).toBeTruthy();
    const before = reads();
    listed = [summary(NEW)];
    await rerun(null);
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
