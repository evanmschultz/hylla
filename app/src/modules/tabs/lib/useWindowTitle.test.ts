// @vitest-environment jsdom
import { renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const app = vi.hoisted(() => ({
  name: "Hylla Test",
  setTitle: vi.fn(async (_t: string) => {}),
}));

vi.mock("@tauri-apps/api/app", () => ({
  getName: async () => app.name,
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setTitle: app.setTitle }),
}));

import { useWindowTitle } from "./useWindowTitle";

beforeEach(() => {
  app.setTitle.mockClear();
  document.title = "";
});

describe("useWindowTitle", () => {
  it("falls back to the running build's product name", async () => {
    renderHook(() => useWindowTitle(undefined, null));
    await waitFor(() =>
      expect(app.setTitle).toHaveBeenCalledWith("Hylla Test"),
    );
    expect(document.title).toBe("Hylla Test");
    expect(app.setTitle.mock.calls.flat()).not.toContain("Hylla");
  });

  it("uses the stable product name on a stable build", async () => {
    app.name = "Hylla";
    try {
      renderHook(() => useWindowTitle(undefined, null));
      await waitFor(() => expect(app.setTitle).toHaveBeenCalledWith("Hylla"));
    } finally {
      app.name = "Hylla Test";
    }
  });

  it("prefers the project name over the product name", async () => {
    renderHook(() => useWindowTitle(undefined, "/Users/me/projects/hylla"));
    await waitFor(() => expect(app.setTitle).toHaveBeenCalledWith("hylla"));
    expect(app.setTitle.mock.calls.flat()).not.toContain("Hylla Test");
  });
});
