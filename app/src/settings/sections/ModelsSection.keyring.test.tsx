// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const prefs = vi.hoisted(() => ({ customEndpoints: [{ id: "ep1" }] }));
const keyring = vi.hoisted(() => ({
  getAllKeys: vi.fn<() => Promise<unknown>>(),
  getAllCustomEndpointKeys: vi.fn<() => Promise<unknown>>(),
  reportKeyringError: vi.fn(),
  reportKeyringWriteError: vi.fn(),
  clearKey: vi.fn(),
  clearCustomEndpointKey: vi.fn(),
  setKey: vi.fn(),
  setCustomEndpointKey: vi.fn(),
}));

vi.mock("@/modules/ai/lib/keyring", () => keyring);
vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (select: (s: typeof prefs) => unknown) => select(prefs),
}));
vi.mock("@/modules/settings/store", () => ({}));
vi.mock("@/modules/ai/store/chatStore", () => ({ useChatStore: {} }));
vi.mock("@/settings/sections/AlgoModelsPanel", () => ({
  AlgoModelsPanel: () => null,
}));
vi.mock("@/settings/sections/EmbeddingRoutePanel", () => ({
  EmbeddingRoutePanel: () => null,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));

import { ModelsSection } from "./ModelsSection";

/** A read that never answers, so only the other one decides the screen. */
const never = () => new Promise<never>(() => {});

beforeEach(() => {
  for (const fn of Object.values(keyring)) fn.mockReset();
});
afterEach(cleanup);

describe("a keychain that cannot be read", () => {
  it("says so instead of showing no keys", async () => {
    const failure = new Error("keychain locked");
    keyring.getAllKeys.mockRejectedValue(failure);
    keyring.getAllCustomEndpointKeys.mockImplementation(never);

    render(<ModelsSection />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Saved API keys could not be read");
    expect(keyring.reportKeyringError).toHaveBeenCalledWith(failure);
    expect(screen.queryByText("Loading…")).toBeNull();
  });

  it("treats a failed endpoint read the same way", async () => {
    const failure = new Error("keychain locked");
    keyring.getAllKeys.mockImplementation(never);
    keyring.getAllCustomEndpointKeys.mockRejectedValue(failure);

    render(<ModelsSection />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Saved API keys could not be read");
    expect(keyring.reportKeyringError).toHaveBeenCalledWith(failure);
  });

  it("reads again on Try again", async () => {
    keyring.getAllKeys.mockRejectedValue(new Error("keychain locked"));
    keyring.getAllCustomEndpointKeys.mockImplementation(never);

    render(<ModelsSection />);
    const retry = await screen.findByRole("button", { name: "Try again" });
    expect(keyring.getAllKeys).toHaveBeenCalledTimes(1);

    await act(async () => {
      fireEvent.click(retry);
    });

    await waitFor(() => expect(keyring.getAllKeys).toHaveBeenCalledTimes(2));
    expect(keyring.getAllCustomEndpointKeys).toHaveBeenCalledTimes(2);
    await screen.findByRole("alert");
  });
});
