// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ModelsSection } from "./ModelsSection";
import { type Call, settingsHost } from "./settingsHost.test-support";

// Models as this build ships it: every module real, the native side answered
// through Tauri's own IPC mock. Installed before any module loads: some ask
// the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

let calls: Call[];

beforeEach(() => {
  ({ calls } = settingsHost());
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("a build without the in-app AI chat", () => {
  it("shows only Hylla's own models and never reads the keychain", async () => {
    await act(async () => {
      render(<ModelsSection />);
    });

    expect(screen.getByTestId("embed-route-panel")).toBeTruthy();
    expect(screen.getByTestId("algo-models-panel")).toBeTruthy();
    // Nothing that belongs to the chat: providers, default model, voice.
    expect(screen.queryByText("Providers")).toBeNull();
    expect(screen.queryByRole("button", { name: /add provider/i })).toBeNull();
    expect(screen.queryByText(/keychain/i)).toBeNull();
    expect(
      calls.filter((c) => c.cmd.startsWith("secrets_")).map((c) => c.cmd),
    ).toEqual([]);
    // Hylla's own models are read from the desktop.
    expect(calls.map((c) => c.cmd)).toContain("hylla_model_settings_list");
  });

  it("shows its title, its hint and its three panels, in that order", async () => {
    await act(async () => {
      render(<ModelsSection />);
    });

    const heading = screen.getByRole("heading", { level: 1 });
    expect(heading.textContent).toBe("Models");
    expect(screen.getAllByRole("heading", { level: 1 })).toHaveLength(1);
    const hint = screen.getByText("Models for embeddings and algorithms.");
    expect(hint.tagName).toBe("P");
    // The page is the header and the three panels, and nothing else.
    const header = heading.closest("[data-setting-title]");
    expect(header?.getAttribute("data-setting-title")).toBe("Models");
    const page = header?.parentElement;
    const parts = Array.from(page?.children ?? []).map(
      (el) =>
        el.getAttribute("data-testid") ?? el.getAttribute("data-setting-title"),
    );
    expect(parts).toEqual([
      "Models",
      "embed-route-panel",
      "algo-models-panel",
      "concept-thresholds-panel",
    ]);
  });
});
