// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { create } from "zustand";

type Prefs = { autocompleteProvider: string; autocompleteModelId: string };

const prefs = vi.hoisted(() => ({ store: null as unknown }));
const keyring = vi.hoisted(() => ({
  getKey: vi.fn<(p: string) => Promise<string | null>>(),
  getCustomEndpointKey: vi.fn<(id: string) => Promise<string | null>>(),
  reportKeyringError: vi.fn(),
}));
const keysChanged = vi.hoisted(() => ({ fire: () => {} }));

vi.mock("@/modules/ai/lib/keyring", () => keyring);
vi.mock("@/modules/settings/preferences", () => ({
  get usePreferencesStore() {
    return prefs.store;
  },
}));
vi.mock("@/modules/settings/store", () => ({
  onKeysChanged: async (cb: () => void) => {
    keysChanged.fire = cb;
    return () => {};
  },
}));

import { useAutocompleteKey } from "./useAutocompleteKey";

const store = create<Prefs>(() => ({
  autocompleteProvider: "openai",
  autocompleteModelId: "gpt",
}));
prefs.store = store;

/** A read that settles only when the test says so. */
function pending() {
  let resolve!: (v: string | null) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<string | null>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

beforeEach(() => {
  keyring.getKey.mockReset();
  keyring.getCustomEndpointKey.mockReset();
  keyring.reportKeyringError.mockReset();
  store.setState({
    autocompleteProvider: "openai",
    autocompleteModelId: "gpt",
  });
});

// A hook left mounted stays subscribed to the shared store and would consume
// the next test's queued reads.
afterEach(cleanup);

describe("the autocomplete key", () => {
  it("reports a failed read and holds no key", async () => {
    const failure = new Error("keychain locked");
    keyring.getKey.mockRejectedValueOnce(failure);

    const { result } = renderHook(() => useAutocompleteKey());

    await waitFor(() =>
      expect(keyring.reportKeyringError).toHaveBeenCalledWith(failure),
    );
    expect(result.current.current).toBeNull();
  });

  it("never sends the old provider's key to a new one", async () => {
    keyring.getKey.mockResolvedValueOnce("sk-openai");
    const { result } = renderHook(() => useAutocompleteKey());
    await waitFor(() => expect(result.current.current).toBe("sk-openai"));

    const next = pending();
    keyring.getKey.mockReturnValueOnce(next.promise);
    act(() => store.setState({ autocompleteProvider: "groq" }));

    // While the new key is still being read, the old one is already gone.
    expect(keyring.getKey).toHaveBeenLastCalledWith("groq");
    expect(result.current.current).toBeNull();

    // And a read that fails leaves it gone.
    await act(async () => {
      next.reject(new Error("keychain locked"));
      await next.promise.catch(() => {});
    });
    expect(result.current.current).toBeNull();
    expect(keyring.reportKeyringError).toHaveBeenCalledTimes(1);
  });

  it("keeps the newest read when an older one answers last", async () => {
    const first = pending();
    const second = pending();
    keyring.getKey
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);
    const { result } = renderHook(() => useAutocompleteKey());
    await waitFor(() => expect(keysChanged.fire).toBeTypeOf("function"));

    act(() => keysChanged.fire());
    await act(async () => {
      second.resolve("sk-new");
      await second.promise;
    });
    await act(async () => {
      first.resolve("sk-old");
      await first.promise;
    });

    expect(result.current.current).toBe("sk-new");
  });

  it("reports a failure after a saved key changes", async () => {
    keyring.getKey.mockResolvedValueOnce("sk-a");
    const { result } = renderHook(() => useAutocompleteKey());
    await waitFor(() => expect(result.current.current).toBe("sk-a"));

    const failure = new Error("User interaction is not allowed.");
    keyring.getKey.mockRejectedValueOnce(failure);
    act(() => keysChanged.fire());

    await waitFor(() =>
      expect(keyring.reportKeyringError).toHaveBeenCalledWith(failure),
    );
    expect(result.current.current).toBeNull();
  });

  it("reads an endpoint's own slot for an OpenAI-compatible model", async () => {
    keyring.getCustomEndpointKey.mockResolvedValueOnce("sk-ep");
    store.setState({
      autocompleteProvider: "openai-compatible",
      autocompleteModelId: "compat-ep1",
    });
    const { result } = renderHook(() => useAutocompleteKey());
    await waitFor(() => expect(result.current.current).toBe("sk-ep"));
    expect(keyring.getKey).not.toHaveBeenCalled();
  });
});
