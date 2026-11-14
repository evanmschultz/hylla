// @vitest-environment jsdom
import { answerIpc } from "@/modules/settings/store.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import { renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  clearMocks();
  vi.resetModules();
});

describe("the main window's settings", () => {
  it("load from the desktop's saved rows as the window starts", async () => {
    // The desktop's settings.db over Tauri's IPC; the store and the hook are real.
    const calls = answerIpc({ desktop: { fontSize: 18 }, files: {} });
    vi.resetModules();
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { usePreferencesBoot } = await import("./usePreferencesBoot");
    expect(usePreferencesStore.getState().hydrated).toBe(false);

    renderHook(() => usePreferencesBoot());

    await waitFor(() =>
      expect(usePreferencesStore.getState().hydrated).toBe(true),
    );
    expect(usePreferencesStore.getState().fontSize).toBe(18);
    expect(calls.map((c) => c.cmd)).toContain("hylla_app_store_entries");
  });
});
