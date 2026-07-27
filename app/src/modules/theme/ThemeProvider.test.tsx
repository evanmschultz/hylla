import { describe, expect, it, vi } from "vitest";
import type { ThemeAuthoritySnapshot } from "./customThemes";

vi.mock("@/modules/settings/store", () => ({
  DEFAULT_THEME_ID: "terax-default",
  loadPreferences: vi.fn(),
  onPreferencesChange: vi.fn(),
  setTheme: vi.fn(),
  setThemeId: vi.fn(),
}));

vi.mock("./customThemes", async (importOriginal) => {
  const original = await importOriginal<typeof import("./customThemes")>();
  return {
    ...original,
    loadThemeAuthoritySnapshot: vi.fn(),
    onCustomThemesChange: vi.fn(),
    selectAuthoritativeTheme: vi.fn(),
  };
});
vi.mock("./SurfaceLayer", () => ({ SurfaceLayer: () => null }));
vi.mock("./applyTheme", () => ({
  applyTheme: vi.fn(),
  clearTheme: vi.fn(),
}));

import {
  loadAndAdoptThemeAuthority,
  projectThemeAuthoritySnapshot,
  selectAndAdoptThemeAuthority,
  ThemeAuthorityFeed,
} from "./ThemeProvider";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function snapshot(
  revision: number,
  selectedThemeId = "terax-default",
): ThemeAuthoritySnapshot {
  return {
    schemaVersion: 1,
    revision,
    replayReceiptCapacity: 256,
    oldestReplayRevision: 1,
    selectedThemeId,
    records: [],
    usableRecords: [],
    conflicts: [],
    migrationDiagnostics: [],
  };
}

describe("ThemeAuthorityFeed", () => {
  it("publishes only the newest event-triggered load", async () => {
    const first = deferred<ThemeAuthoritySnapshot>();
    const second = deferred<ThemeAuthoritySnapshot>();
    const callbacks: Array<() => void> = [];
    const publish = vi.fn();
    const publishError = vi.fn();
    const feed = new ThemeAuthorityFeed({
      load: vi
        .fn()
        .mockReturnValueOnce(first.promise)
        .mockReturnValueOnce(second.promise),
      subscribe: vi.fn(async (callback) => {
        callbacks.push(callback);
        return vi.fn();
      }),
    });

    feed.start(publish, publishError);
    await Promise.resolve();
    callbacks[0]?.();
    second.resolve(snapshot(2, "newer"));
    await second.promise;
    first.resolve(snapshot(1, "stale"));
    await first.promise;
    await Promise.resolve();

    expect(publish).toHaveBeenCalledTimes(1);
    expect(publish).toHaveBeenCalledWith(
      expect.objectContaining({ revision: 2, selectedThemeId: "newer" }),
    );
    expect(publishError).not.toHaveBeenCalled();
  });

  it("fences stale failures and closes late Strict-mode listeners", async () => {
    const load = deferred<ThemeAuthoritySnapshot>();
    const listener = deferred<() => void>();
    const stop = vi.fn();
    const publish = vi.fn();
    const publishError = vi.fn();
    const loadSnapshot = vi.fn(() => load.promise);
    const feed = new ThemeAuthorityFeed({
      load: loadSnapshot,
      subscribe: vi.fn(() => listener.promise),
    });

    const close = feed.start(publish, publishError);
    expect(loadSnapshot).not.toHaveBeenCalled();
    close();
    listener.resolve(stop);
    load.reject(new Error("stale failure"));
    await Promise.allSettled([listener.promise, load.promise]);
    await Promise.resolve();

    expect(stop).toHaveBeenCalledOnce();
    expect(publish).not.toHaveBeenCalled();
    expect(publishError).not.toHaveBeenCalled();
  });

  it("surfaces current listener registration failures", async () => {
    const publishError = vi.fn();
    const feed = new ThemeAuthorityFeed({
      load: vi.fn(async () => snapshot(1)),
      subscribe: vi.fn(async () => {
        throw new Error("listener denied");
      }),
    });

    feed.start(vi.fn(), publishError);
    await Promise.resolve();
    await Promise.resolve();

    expect(publishError).toHaveBeenCalledWith("listener denied");
  });
});

describe("theme authority arbitration", () => {
  it("returns and mirrors newer event selection Y when older local X resolves", async () => {
    const pendingSelection = deferred<{
      snapshot: ThemeAuthoritySnapshot;
    }>();
    const cursor = {
      revision: 1,
      selectedThemeId: "theme-t",
    };
    const adopt = (view: ReturnType<typeof projectThemeAuthoritySnapshot>) => {
      if (view.revision >= cursor.revision) {
        cursor.revision = view.revision;
        cursor.selectedThemeId = view.selectedThemeId;
      }
      return cursor.selectedThemeId;
    };
    const persist = vi.fn(async () => undefined);
    const selected = selectAndAdoptThemeAuthority("theme-x", {
      select: vi.fn(() => pendingSelection.promise) as never,
      persist,
      adopt,
      current: () => cursor.selectedThemeId,
      compatibilityError: vi.fn(),
    });

    adopt(projectThemeAuthoritySnapshot(snapshot(3, "theme-y")));
    pendingSelection.resolve({ snapshot: snapshot(2, "theme-x") });

    await expect(selected).resolves.toBe("theme-y");
    expect(persist).toHaveBeenCalledWith("theme-y");
    expect(cursor.selectedThemeId).toBe("theme-y");
  });

  it("keeps the retained id when a non-mutating refresh loads an older view", async () => {
    const cursor = {
      revision: 5,
      selectedThemeId: "theme-y",
    };
    const adopt = (view: ReturnType<typeof projectThemeAuthoritySnapshot>) => {
      if (view.revision >= cursor.revision) {
        cursor.revision = view.revision;
        cursor.selectedThemeId = view.selectedThemeId;
      }
      return cursor.selectedThemeId;
    };

    await expect(
      loadAndAdoptThemeAuthority({
        load: vi.fn(async () => snapshot(4, "theme-x")),
        adopt,
        current: () => cursor.selectedThemeId,
      }),
    ).resolves.toBe("theme-y");
    expect(cursor).toEqual({ revision: 5, selectedThemeId: "theme-y" });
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
    const view = projectThemeAuthoritySnapshot({
      ...snapshot(7, "custom"),
      records: [usable, rawA, rawB, rawInvalid],
      usableRecords: [usable],
      conflicts: [
        { index: 1, id: "duplicate", reasons: ["duplicate"] },
        { index: 2, id: "duplicate", reasons: ["duplicate"] },
        { index: 3, reasons: ["invalid-shape"] },
      ],
    });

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
