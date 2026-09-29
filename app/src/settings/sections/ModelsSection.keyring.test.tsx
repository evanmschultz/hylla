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

// The shipped value is false; the keychain cases below cover the kept chat code
// as it runs once a build turns the chat back on.
const availability = vi.hoisted(() => ({ chat: true }));

vi.mock("@/modules/ai/lib/availability", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/modules/ai/lib/availability")>()),
  get AI_CHAT_ON_THIS_BUILD() {
    return availability.chat;
  },
}));
vi.mock("@/modules/ai/lib/keyring", () => keyring);
vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (select: (s: typeof prefs) => unknown) => select(prefs),
}));
vi.mock("@/modules/settings/store", () => ({}));
vi.mock("@/modules/ai/store/chatStore", () => ({ useChatStore: {} }));
vi.mock("@/settings/sections/AlgoModelsPanel", () => ({
  AlgoModelsPanel: () => <p>algo models panel</p>,
}));
vi.mock("@/settings/sections/EmbeddingRoutePanel", () => ({
  EmbeddingRoutePanel: () => <p>embedding route panel</p>,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));

import { ModelsSection } from "./ModelsSection";

/** A read that never answers, so only the other one decides the screen. */
const never = () => new Promise<never>(() => {});

beforeEach(() => {
  availability.chat = true;
  for (const fn of Object.values(keyring)) fn.mockReset();
});
afterEach(cleanup);

describe("a build without the in-app AI chat", () => {
  it("shows only Hylla's own models and never reads the keychain", async () => {
    availability.chat = false;
    keyring.getAllKeys.mockResolvedValue({});
    keyring.getAllCustomEndpointKeys.mockResolvedValue({});

    render(<ModelsSection />);

    expect(screen.getByText("embedding route panel")).toBeTruthy();
    expect(screen.getByText("algo models panel")).toBeTruthy();
    // Nothing that belongs to the chat: providers, default model, voice.
    expect(screen.queryByText("Providers")).toBeNull();
    expect(screen.queryByRole("button", { name: /add provider/i })).toBeNull();
    expect(screen.queryByText(/keychain/i)).toBeNull();
    expect(screen.queryByText("Loading…")).toBeNull();
    await act(async () => {});
    expect(keyring.getAllKeys).not.toHaveBeenCalled();
    expect(keyring.getAllCustomEndpointKeys).not.toHaveBeenCalled();
  });

  it("control: the same render with the chat on reads the keychain", async () => {
    keyring.getAllKeys.mockImplementation(never);
    keyring.getAllCustomEndpointKeys.mockImplementation(never);

    render(<ModelsSection />);

    await waitFor(() => expect(keyring.getAllKeys).toHaveBeenCalledTimes(1));
    expect(screen.getByText("Loading…")).toBeTruthy();
  });
});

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
