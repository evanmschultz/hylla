// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { EmbeddingRoutePanel } from "./EmbeddingRoutePanel";
import { settingsHost } from "./settingsHost.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

beforeAll(() => {
  // jsdom lays out nothing; Radix scrolls its chosen option into view.
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(async () => {
  cleanup();
  // Native unlisten calls must finish before their IPC mock is cleared.
  await new Promise((resolve) => setTimeout(resolve, 0));
  clearMocks();
  vi.restoreAllMocks();
});

it("keeps the first fallback choice controlled on an undeclared route", async () => {
  const native = settingsHost();
  const warning = vi.spyOn(console, "warn");

  await act(async () => {
    render(<EmbeddingRoutePanel />);
  });
  expect(screen.getByText("No embedding route declared.")).toBeTruthy();
  expect(native.desktop.calls("hylla_model_settings_list")).toHaveLength(1);
  expect(native.desktop.calls("hylla_provider_settings_list")).toHaveLength(1);

  fireEvent.click(screen.getByRole("button", { name: "Declare route" }));
  fireEvent.click(
    screen.getByRole("button", { name: "Show limits and timeouts" }),
  );
  const fallback = screen.getByRole("combobox", { name: "Over the limit" });
  expect(fallback.textContent).toBe("Choose");

  fireEvent.keyDown(fallback, { key: "ArrowDown" });
  await act(async () => {
    fireEvent.click(screen.getByRole("option", { name: "Skip it and say so" }));
  });

  expect(fallback.textContent).toBe("Skip it and say so");
  expect(native.desktop.refused()).toEqual([]);
  expect(
    warning.mock.calls
      .map((args) => args.map(String).join(" "))
      .filter((message) => /controlled/i.test(message)),
  ).toEqual([]);
});
