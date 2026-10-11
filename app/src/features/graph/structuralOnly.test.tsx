// @vitest-environment jsdom

/**
 * A structure-only artifact must never look like an embedded one that is
 * merely not summarised yet (DL-320 item 4). Locks the label on the two
 * surfaces that show summary state: the artifact picker row and the node
 * detail panel. Each case has an unlabelled control, so a label rendered
 * everywhere would fail too.
 */

import { desktop } from "@/features/kanban/desktop.test-support";
import type { ArtifactRef, ArtifactSummary, NodeDetail } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import ArtifactPane from "./ArtifactPane";
import { NodeDetailPanel } from "./NodeDetailPanel";
import { useGraphStore } from "./store";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const STRUCTURAL: ArtifactRef = { artifact_id: "structural", branch: "main" };
const EMBEDDED: ArtifactRef = { artifact_id: "embedded", branch: "main" };

function detail(structuralOnly: boolean): NodeDetail {
  return {
    node: {
      core: {
        id: "structural@main/lib.rs",
        scope: { Artifact: STRUCTURAL },
        kind: "file.Source",
        name: "lib.rs",
        locator: null,
        content: null,
        ...(structuralOnly ? { structural_only: true } : {}),
      },
      version: { version_start: 1000000, version_end: null },
      enrichment: null,
    },
    incoming: [],
    outgoing: [],
  } as NodeDetail;
}

const noFold = { canFold: false, isFolded: false, toggle: () => {} };

async function openDetail(structuralOnly: boolean): Promise<void> {
  useGraphStore.setState({
    scope: { Artifact: STRUCTURAL },
    selection: "structural@main/lib.rs",
  });
  const { client } = desktop({
    hylla_node_detail: () => detail(structuralOnly),
  });
  await act(async () => {
    render(<NodeDetailPanel client={client} selectedFold={noFold} />);
  });
}

describe("structure-only label", () => {
  afterEach(() => {
    cleanup();
    clearMocks();
    useGraphStore.setState({ scope: null, selection: null });
  });

  it("node detail says a structure-only node has no summary or embedding", async () => {
    await openDetail(true);
    const state = screen.getByTestId("node-detail-summary-state");
    expect(state.textContent).toContain("Structure only");
    expect(state.textContent).toContain("no summary");
    expect(state.textContent).toContain("no embedding");
    expect(state.textContent).not.toContain("not yet enriched");
  });

  it("node detail keeps 'not yet enriched' for an unlabelled node", async () => {
    await openDetail(false);
    const state = screen.getByTestId("node-detail-summary-state");
    expect(state.textContent).toBe("not yet enriched");
  });

  it("the picker labels a structure-only artifact instead of a 0% bar", async () => {
    const rows: ArtifactSummary[] = [
      {
        artifact: STRUCTURAL,
        meta: {
          display_name: "structural",
          latest_version: 1000000,
          structural_only: true,
        },
      },
      {
        artifact: EMBEDDED,
        meta: { display_name: "embedded", latest_version: 1000000 },
      },
    ];
    const { client } = desktop({ hylla_list_artifacts: () => rows });
    await act(async () => {
      render(<ArtifactPane client={client} />);
    });

    const label = screen.getByTestId("artifact-row-structural-structural-only");
    expect(label.textContent).toContain("Structure only");
    expect(screen.queryByTestId("artifact-row-structural-coverage")).toBeNull();
    expect(
      screen.queryByTestId("artifact-row-embedded-structural-only"),
    ).toBeNull();
    expect(screen.getByTestId("artifact-row-embedded-coverage")).not.toBeNull();
  });
});
