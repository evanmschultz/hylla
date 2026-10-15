// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// The desktop at Tauri's IPC, answering before any module loads: a phone the
// computer removed reaches nothing, so every read comes back empty.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC(() => null, { shouldMockEvents: true });
});

import { setLinkRemoved } from "@/lib/remote/linkStatus";
import { SourceControlPanel } from "./SourceControlPanel";
import type { SourceControlSummary } from "./useSourceControl";

/** What the panel holds when no read reached a repository. */
const nothingRead: SourceControlSummary = {
  workspace: { env: { kind: "local" }, key: "local" } as never,
  repo: null,
  status: null,
  changedCount: 0,
  upstream: null,
  ahead: 0,
  behind: 0,
  hasRepo: false,
  isLoading: false,
  localError: null,
  busyAction: null,
  lastRemoteError: null,
  applyStatus: () => {},
  refresh: async () => {},
  runRemoteAction: async () => ({}) as never,
};

const panel = () => (
  <SourceControlPanel
    open
    sourceControl={nothingRead}
    onOpenGitGraph={() => {}}
    onOpenDiff={() => {}}
    onOpenFile={() => {}}
    onNavigateToPath={() => {}}
  />
);

afterEach(() => {
  cleanup();
  setLinkRemoved(false);
});

/**
 * The ruling: on a phone the computer removed, every surface names the
 * removal or stays quiet, and only the band says why. "No repository" would
 * give a wrong reason for a read that never reached the computer.
 */
describe("source control on a phone the computer removed", () => {
  it("says only that source control is off, never that there is no repository", () => {
    render(panel());
    // Control: with nothing read and no removal, the panel says no repository.
    const before = screen.queryByText("No repository") !== null;

    act(() => setLinkRemoved(true));
    expect({
      before,
      off: screen.queryByText("Source control is off.") !== null,
      noRepo: screen.queryByText("No repository"),
      cause: /removed|pair again/i.test(document.body.textContent ?? ""),
    }).toEqual({ before: true, off: true, noRepo: null, cause: false });
  });
});
