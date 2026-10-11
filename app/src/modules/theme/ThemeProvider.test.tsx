// @vitest-environment jsdom

import { emit } from "@tauri-apps/api/event";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ThemeAuthoritySnapshot } from "./customThemes";
import { authority, themeDesk } from "./themeDesk.test-support";
// Transformed while collecting, where no timeout runs: cold, under load, the
// first `beforeEach` re-import outlasts the hook's wait.
import "./ThemeProvider";

/**
 * The authority feed and arbitration run on the real theme client and the
 * real settings store; only the desktop answers, through Tauri's IPC mock.
 */

const CHANGED = "hylla://theme-authority-changed";
const IDS = ["theme-t", "theme-x", "theme-y", "newer", "stale"];

type Provider = typeof import("./ThemeProvider");
type Client = typeof import("./customThemes");
type Store = typeof import("@/modules/settings/store");
let provider: Provider;
let client: Client;
let store: Store;

beforeEach(async () => {
  // The client keeps the newest snapshot it has seen; each test starts with
  // none, as a fresh launch does.
  vi.resetModules();
  provider = await import("./ThemeProvider");
  client = await import("./customThemes");
  store = await import("@/modules/settings/store");
});

afterEach(() => {
  clearMocks();
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function realFeed() {
  return new provider.ThemeAuthorityFeed({
    load: client.loadThemeAuthoritySnapshot,
    subscribe: client.onCustomThemesChange,
  });
}

/** Lets every settled promise run its handlers. */
async function settle(): Promise<void> {
  await new Promise((r) => setTimeout(r, 0));
}

describe("ThemeAuthorityFeed", () => {
  it("publishes only the newest event-triggered load", async () => {
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    const loads = [first.promise, second.promise];
    const sent = themeDesk({
      theme_authority_snapshot: () => loads.shift(),
    });
    const publish = vi.fn();
    const publishError = vi.fn();

    realFeed().start(publish, publishError);
    await vi.waitFor(() =>
      expect(
        sent.filter((s) => s.cmd === "theme_authority_snapshot"),
      ).toHaveLength(1),
    );
    await emit(CHANGED, {
      schemaVersion: 1,
      requestId: "00000000-0000-4000-8000-000000000002",
      revision: 2,
      outcome: "committed",
    });
    await vi.waitFor(() =>
      expect(
        sent.filter((s) => s.cmd === "theme_authority_snapshot"),
      ).toHaveLength(2),
    );
    second.resolve(authority(2, "newer", IDS));
    await vi.waitFor(() => expect(publish).toHaveBeenCalledTimes(1));
    first.resolve(authority(1, "stale", IDS));
    await settle();

    expect(publish).toHaveBeenCalledTimes(1);
    expect(publish).toHaveBeenCalledWith(
      expect.objectContaining({ revision: 2, selectedThemeId: "newer" }),
    );
    expect(publishError).not.toHaveBeenCalled();
  });

  it("fences stale failures and closes late Strict-mode listeners", async () => {
    const listener = deferred<number>();
    const sent = themeDesk(
      {
        "plugin:event|listen": () => listener.promise,
        "plugin:event|unlisten": () => null,
        theme_authority_snapshot: () => {
          throw new Error("stale failure");
        },
      },
      { events: false },
    );
    const publish = vi.fn();
    const publishError = vi.fn();

    const close = realFeed().start(publish, publishError);
    close();
    listener.resolve(7);
    await settle();

    // The listener that came back after the close is closed at once, and
    // nothing is loaded for a feed nobody holds.
    expect(sent.map((s) => s.cmd)).toEqual([
      "plugin:event|listen",
      "plugin:event|unlisten",
    ]);
    expect(sent[1]?.args).toEqual({ event: CHANGED, eventId: 7 });
    expect(publish).not.toHaveBeenCalled();
    expect(publishError).not.toHaveBeenCalled();
  });

  it("surfaces current listener registration failures", async () => {
    themeDesk(
      {
        "plugin:event|listen": () => {
          throw new Error("listener denied");
        },
      },
      { events: false },
    );
    const publishError = vi.fn();

    realFeed().start(vi.fn(), publishError);
    await vi.waitFor(() =>
      expect(publishError).toHaveBeenCalledWith("listener denied"),
    );
  });
});

describe("theme authority arbitration", () => {
  it("returns and mirrors newer event selection Y when older local X resolves", async () => {
    const pendingSelection = deferred<unknown>();
    let request: { requestId: string; expectedRevision: number } | undefined;
    const sent = themeDesk({
      theme_authority_snapshot: () => authority(1, "theme-t", IDS),
      theme_authority_mutate: (args) => {
        request = args.request as typeof request;
        return pendingSelection.promise;
      },
      hylla_app_store_set: () => null,
    });
    const cursor = {
      revision: 1,
      selectedThemeId: "theme-t",
    };
    const adopt = (
      view: ReturnType<Provider["projectThemeAuthoritySnapshot"]>,
    ) => {
      if (view.revision >= cursor.revision) {
        cursor.revision = view.revision;
        cursor.selectedThemeId = view.selectedThemeId;
      }
      return cursor.selectedThemeId;
    };
    const compatibilityError = vi.fn();
    const selected = provider.selectAndAdoptThemeAuthority("theme-x", {
      select: client.selectAuthoritativeTheme,
      persist: store.setThemeId,
      adopt,
      current: () => cursor.selectedThemeId,
      compatibilityError,
    });
    await vi.waitFor(() => expect(request).toBeDefined());

    adopt(provider.projectThemeAuthoritySnapshot(authority(3, "theme-y", IDS)));
    pendingSelection.resolve({
      status: "committed",
      requestId: request?.requestId,
      revision: 2,
      snapshot: authority(2, "theme-x", IDS),
      repairs: [],
      delivery: { status: "delivered" },
    });

    await expect(selected).resolves.toBe("theme-y");
    expect(request?.expectedRevision).toBe(1);
    expect(
      sent.filter((s) => s.cmd === "hylla_app_store_set").map((s) => s.args),
    ).toEqual([{ store: "settings", key: "themeId", value: "theme-y" }]);
    expect(cursor.selectedThemeId).toBe("theme-y");
    expect(compatibilityError).not.toHaveBeenCalled();
  });

  it("keeps the retained id when a non-mutating refresh loads an older view", async () => {
    const sent = themeDesk({
      theme_authority_snapshot: () => authority(4, "theme-x", IDS),
    });
    const cursor = {
      revision: 5,
      selectedThemeId: "theme-y",
    };
    const adopt = (
      view: ReturnType<Provider["projectThemeAuthoritySnapshot"]>,
    ) => {
      if (view.revision >= cursor.revision) {
        cursor.revision = view.revision;
        cursor.selectedThemeId = view.selectedThemeId;
      }
      return cursor.selectedThemeId;
    };

    await expect(
      provider.loadAndAdoptThemeAuthority({
        load: client.loadThemeAuthoritySnapshot,
        adopt,
        current: () => cursor.selectedThemeId,
      }),
    ).resolves.toBe("theme-y");
    expect(cursor).toEqual({ revision: 5, selectedThemeId: "theme-y" });
    // Read, never written.
    expect(sent.map((s) => s.cmd)).toEqual(["theme_authority_snapshot"]);
  });
});

describe("projectThemeAuthoritySnapshot", () => {
  it("keeps usable records separate and groups quarantined raw records", () => {
    const usable = {
      id: "custom",
      name: "Custom",
      variants: { dark: { colors: { background: "#000" } } },
    };
    const rawA = { id: "duplicate", name: "A", variants: {} };
    const rawB = { id: "duplicate", name: "B", variants: {} };
    const rawInvalid = { bad: true };
    const snapshot: ThemeAuthoritySnapshot = {
      ...authority(7, "custom"),
      records: [usable, rawA, rawB, rawInvalid],
      usableRecords: [usable],
      conflicts: [
        { index: 1, id: "duplicate", reasons: ["duplicate"] },
        { index: 2, id: "duplicate", reasons: ["duplicate"] },
        { index: 3, reasons: ["invalid-shape"] },
      ],
    };
    const view = provider.projectThemeAuthoritySnapshot(snapshot);

    expect(view.selectedThemeId).toBe("custom");
    expect(view.customThemes).toEqual([usable]);
    expect(view.customThemeConflicts).toEqual([
      {
        id: "duplicate",
        reasons: ["duplicate"],
        records: [
          { index: 1, theme: rawA },
          { index: 2, theme: rawB },
        ],
      },
      {
        reasons: ["invalid-shape"],
        records: [{ index: 3, theme: rawInvalid }],
      },
    ]);
  });
});
