// @vitest-environment jsdom
import { Slider } from "@/components/ui/slider";
import { DEFAULT_THEME_ID, ThemeProvider, useTheme } from "@/modules/theme";
import type { ThemeAuthorityJsonValue } from "@/modules/theme/customThemes";
import {
  idb,
  installFakeIndexedDb,
} from "@/modules/theme/indexedDb.test-support";
import { LEGACY_THEME_FILE_EXT } from "@/modules/theme/themeFileExt";
import type { Theme } from "@/modules/theme/types";
import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type Answer,
  type Call,
  settingsHost,
  themeAuthority,
} from "./settingsHost.test-support";
import {
  assertBoundedFiles,
  backgroundBlurValueText,
  backgroundOpacityValueText,
  completeThemeMutationSelection,
  importBackgroundTransaction,
  importCustomThemeTransaction,
  inferredMimeType,
  reconcileThemeRemovalOutcome,
  refreshAndAdoptThemeAuthority,
  removeBackgroundTransaction,
  removeCustomThemeTransaction,
  repairCustomThemeTransaction,
  ThemeMutationSerialQueue,
  TransactionError,
} from "./ThemesSection";

// Every transaction runs its real steps: the custom-theme client, the settings
// store and the background-image store. Only what sits outside Hylla answers:
// the desktop, through Tauri's own IPC mock, and the browser's IndexedDB,
// which jsdom lacks. Installed before any module loads: some ask the host as
// they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});
installFakeIndexedDb();

// One desktop for the whole file: the custom-theme client keeps the last
// revision it saw for as long as the page lives, as it does in the app.
const themes = themeAuthority();

/** The desktop's app-config folder, its path joins and its file delete. */
const PATHS: Record<string, Answer> = {
  "plugin:path|resolve_directory": () => "/config",
  "plugin:path|join": ({ paths }) => (paths as string[]).join("/"),
  fs_delete: () => null,
};

/** Where background images live in the browser. */
const BG_DB = "hylla-bg-images";

/** The stored background images, by id. */
function images(): Map<string, Blob> {
  let held = idb.dbs.get(BG_DB);
  if (held === undefined) {
    held = new Map();
    idb.dbs.set(BG_DB, held);
  }
  return held;
}

const theme: Theme = {
  id: "custom",
  name: "Custom",
  variants: { dark: { colors: { background: "#000" } } },
};
const themeRecord: ThemeAuthorityJsonValue = {
  id: "custom",
  name: "Custom",
  variants: { dark: { colors: { background: "#000" } } },
};

/** What the desktop's theme authority holds, as another window left it. */
function seed(records: ThemeAuthorityJsonValue[], selected: string) {
  themes.state.records = structuredClone(records) as { id: string }[];
  themes.state.selected = selected;
  themes.state.revision += 1;
}

let answers: Record<string, Answer>;
let host: { calls: Call[]; disk: { desktop: Record<string, unknown> } };

beforeEach(() => {
  seed([], "terax-default");
  idb.abortCommitOf = null;
  images().clear();
  answers = { ...themes.answers, ...PATHS };
  host = settingsHost(answers);
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

/**
 * The writes each transaction made, in order: theme-authority mutations,
 * theme-file deletes and stored preferences. Reads are left out.
 */
function steps(calls: Call[] = host.calls): string[] {
  return calls.flatMap(({ cmd, args }) => {
    if (cmd === "theme_authority_mutate") {
      const op = (
        args.request as {
          operation: {
            kind: string;
            themeId?: string;
            record?: { id: string };
          };
        }
      ).operation;
      return [`${op.kind}:${op.themeId ?? op.record?.id ?? ""}`];
    }
    if (cmd === "fs_delete") return [`delete-file:${args.path}`];
    if (cmd === "hylla_app_store_set") return [`${args.key}=${args.value}`];
    return [];
  });
}

/** The desktop's answer to a `kind` mutation is garbled: whether it ran is unknown. */
function garble(kind: string) {
  const real = themes.answers.theme_authority_mutate;
  answers.theme_authority_mutate = (args) =>
    (args.request as { operation: { kind: string } }).operation.kind === kind
      ? { status: "garbled" }
      : real(args);
}

/**
 * The desktop refuses to store `key` the first `times` it is asked, saying
 * `said`; `onRefuse` runs as it refuses.
 */
function refuseWrite(
  key: string,
  said: string,
  times = Number.POSITIVE_INFINITY,
  onRefuse: () => void = () => {},
) {
  let refused = 0;
  answers.hylla_app_store_set = (args) => {
    if (args.key === key && refused < times) {
      refused += 1;
      onRefuse();
      throw said;
    }
    host.disk.desktop[args.key as string] = args.value;
    return null;
  };
}

/** The theme provider, mounted on this desktop, for its authority refresh. */
async function provider(): Promise<() => ReturnType<typeof useTheme>> {
  let view: ReturnType<typeof useTheme> | undefined;
  function Probe() {
    view = useTheme();
    return null;
  }
  await act(async () => {
    render(
      <ThemeProvider>
        <Probe />
      </ThemeProvider>,
    );
  });
  // Only what the transaction under test does is counted.
  host.calls.length = 0;
  return () => {
    if (view === undefined) throw new Error("the provider never rendered");
    return view;
  };
}

const THEME_FILE = "/config/themes/custom.hylla-theme";

describe("importCustomThemeTransaction", () => {
  it("serially saves, authoritatively selects, then mirrors the preference", async () => {
    await expect(importCustomThemeTransaction(theme)).resolves.toBe(theme.id);

    expect(steps()).toEqual([
      `upsert:${theme.id}`,
      `select:${theme.id}`,
      `themeId=${theme.id}`,
    ]);
    expect(themes.state.records).toEqual([themeRecord]);
    expect(themes.state.selected).toBe(theme.id);
  });

  it("preserves a committed import and stops the queue on unknown selection", async () => {
    garble("select");
    const result = importCustomThemeTransaction(theme);

    await expect(result).rejects.toMatchObject({
      name: "TransactionError",
      stateKnown: false,
    });
    await expect(result).rejects.toThrow("no destructive rollback");
    // Saved, asked to select once, and nothing undone.
    expect(steps()).toEqual([`upsert:${theme.id}`, `select:${theme.id}`]);
    expect(themes.state.records).toEqual([themeRecord]);
  });

  it("does not attempt selection or rollback after an unknown save outcome", async () => {
    garble("upsert");
    const result = importCustomThemeTransaction(theme);

    await expect(result).rejects.toBeInstanceOf(TransactionError);
    await expect(result).rejects.toMatchObject({ stateKnown: false });
    expect(steps()).toEqual([`upsert:${theme.id}`]);
  });
});

describe("background transactions", () => {
  // A GIF is stored as it is; a still image would be decoded and re-encoded,
  // which jsdom cannot do.
  const file = new File(["GIF89a"], "background.gif", { type: "image/gif" });

  it("publishes the new reference before deleting the previous image", async () => {
    images().set("old", new Blob(["old"]));
    // Whether the previous image was still stored as each preference landed.
    const oldHeld: boolean[] = [];
    answers.hylla_app_store_set = (args) => {
      oldHeld.push(images().has("old"));
      host.disk.desktop[args.key as string] = args.value;
      return null;
    };

    const result = await importBackgroundTransaction(
      { kind: "image", id: "old" },
      file,
    );

    const id = result.id as string;
    expect(result).toEqual({ kind: "image", id });
    expect(steps()).toEqual([
      `backgroundImageId=${id}`,
      "backgroundKind=image",
    ]);
    expect(oldHeld).toEqual([true, true]);
    expect([...images().keys()]).toEqual([id]);
  });

  it("restores preferences and reports an orphan when imported-image cleanup fails", async () => {
    images().set("old", new Blob(["old"]));
    // The kind is refused once, and from then on the image store can commit
    // nothing, so the imported image cannot be taken back out.
    refuseWrite("backgroundKind", "kind save failed", 1, () => {
      idb.abortCommitOf = BG_DB;
    });

    const result = importBackgroundTransaction(
      { kind: "image", id: "old" },
      file,
    );

    await expect(result).rejects.toMatchObject({ stateKnown: true });
    const orphan = [...images().keys()].filter((id) => id !== "old");
    expect(orphan).toHaveLength(1);
    await expect(result).rejects.toMatchObject({ orphanImageIds: orphan });
    expect(host.disk.desktop).toMatchObject({
      backgroundKind: "image",
      backgroundImageId: "old",
    });
  });

  it("restores the previous reference when physical background removal fails", async () => {
    images().set("old", new Blob(["old"]));
    idb.abortCommitOf = BG_DB;

    const result = removeBackgroundTransaction({ kind: "image", id: "old" });

    await expect(result).rejects.toMatchObject({ stateKnown: true });
    expect(steps()).toEqual([
      "backgroundKind=none",
      "backgroundImageId=null",
      "backgroundKind=image",
      "backgroundImageId=old",
    ]);
    expect(images().has("old")).toBe(true);
  });
});

describe("file import bounds", () => {
  it("bounds theme fanout and bytes before reading file contents", () => {
    const files = Array.from(
      { length: 17 },
      (_, index) => new File(["{}"], `theme-${index}.json`),
    );
    expect(() => assertBoundedFiles(files, "theme")).toThrow(
      "at most 16 files",
    );
    expect(() =>
      assertBoundedFiles(
        [new File([new Uint8Array(2 * 1024 * 1024 + 1)], "huge.json")],
        "theme",
      ),
    ).toThrow("exceeds the 2 MiB");
  });

  it("reads dropped current and legacy theme files as JSON", () => {
    expect(inferredMimeType("mine.hylla-theme")).toBe("application/json");
    expect(inferredMimeType(`old${LEGACY_THEME_FILE_EXT}`)).toBe(
      "application/json",
    );
  });

  it("accepts only one bounded background image per transaction", () => {
    expect(() =>
      assertBoundedFiles(
        [new File(["a"], "a.png"), new File(["b"], "b.png")],
        "background",
      ),
    ).toThrow("at most 1 file");
  });
});

function sliderAttributes(markup: string): string {
  return markup.match(/<span\b([^>]*\brole="slider"[^>]*)>/)?.[1] ?? "";
}

describe("background slider accessibility", () => {
  it("names opacity and exposes the same rounded percentage shown visibly", () => {
    const valueText = backgroundOpacityValueText(0.476);
    const attributes = sliderAttributes(
      renderToStaticMarkup(
        <Slider
          value={[0.476]}
          min={0}
          max={1}
          thumbAriaLabels={["Background opacity"]}
          thumbAriaValueTexts={[valueText]}
        />,
      ),
    );

    expect(valueText).toBe("48%");
    expect(attributes).toContain('role="slider"');
    expect(attributes).toContain('aria-label="Background opacity"');
    expect(attributes).toContain('aria-valuetext="48%"');
  });

  it("names blur and gives its pixel value readable singular/plural text", () => {
    expect(backgroundBlurValueText(1)).toBe("1 pixel");
    const attributes = sliderAttributes(
      renderToStaticMarkup(
        <Slider
          value={[12]}
          min={0}
          max={64}
          thumbAriaLabels={["Background blur"]}
          thumbAriaValueTexts={[backgroundBlurValueText(12)]}
        />,
      ),
    );

    expect(attributes).toContain('role="slider"');
    expect(attributes).toContain('aria-label="Background blur"');
    expect(attributes).toContain('aria-valuetext="12 pixels"');
  });
});

describe("removeCustomThemeTransaction", () => {
  it("never touches compatibility files after an unknown authority outcome", async () => {
    seed([themeRecord], theme.id);
    garble("delete");

    const result = removeCustomThemeTransaction(theme);

    await expect(result).rejects.toMatchObject({ stateKnown: false });
    expect(steps()).toEqual([`delete:${theme.id}`]);
  });

  it("restores the exact raw record and authoritative selection when file cleanup fails", async () => {
    seed([themeRecord], theme.id);
    answers.fs_delete = () => {
      throw "file busy";
    };

    const result = removeCustomThemeTransaction(theme);

    await expect(result).rejects.toMatchObject({
      stateKnown: true,
      knownSelectedThemeId: theme.id,
    });
    expect(steps()).toEqual([
      `delete:${theme.id}`,
      `delete-file:${THEME_FILE}`,
      `upsert:${theme.id}`,
      `select:${theme.id}`,
      `themeId=${theme.id}`,
    ]);
    expect(themes.state.records).toEqual([themeRecord]);
    expect(themes.state.selected).toBe(theme.id);
  });

  it("carries the known default selection when only the preference shadow fails", async () => {
    seed([themeRecord], theme.id);
    refuseWrite("themeId", "preference unavailable");

    await expect(removeCustomThemeTransaction(theme)).resolves.toEqual({
      wasSelected: true,
      selectedThemeId: DEFAULT_THEME_ID,
      compatibilityError: "preference unavailable",
    });
    // Nothing is restored: the deletion stands.
    expect(steps()).toEqual([
      `delete:${theme.id}`,
      `delete-file:${THEME_FILE}`,
      `themeId=${DEFAULT_THEME_ID}`,
    ]);
    expect(themes.state.records).toEqual([]);
  });

  it("adopts default before retry and never reselects the deleted id", async () => {
    seed([themeRecord], theme.id);
    const view = await provider();
    refuseWrite("themeId", "preference unavailable");
    const outcome = await removeCustomThemeTransaction(theme);
    // The desktop stops answering reads before the view is reconciled.
    answers.theme_authority_snapshot = () => {
      throw "reload unavailable";
    };
    const before = host.calls.length;
    const adopted: string[] = [];

    const result = reconcileThemeRemovalOutcome(
      theme,
      outcome,
      (id) => adopted.push(id),
      view().refreshThemeAuthority,
    );

    expect(adopted).toEqual([DEFAULT_THEME_ID]);
    await expect(result).rejects.toMatchObject({
      stateKnown: true,
      knownSelectedThemeId: DEFAULT_THEME_ID,
    });
    expect(adopted).toEqual([DEFAULT_THEME_ID]);
    // Asked for the authority once, and selected nothing.
    expect(host.calls.slice(before).map((c) => c.cmd)).toEqual([
      "theme_authority_snapshot",
    ]);
    expect(steps()).not.toContain(`select:${theme.id}`);
  });

  it("uses cross-window receipt selection Y instead of stale caller T or default", async () => {
    // Another window selected Y; this one still thinks T.
    seed([themeRecord], "dracula");
    const view = await provider();
    const outcome = await removeCustomThemeTransaction(theme);
    let callerRef = "everforest";

    await reconcileThemeRemovalOutcome(
      theme,
      outcome,
      (id) => {
        callerRef = id;
      },
      view().refreshThemeAuthority,
    );

    expect(outcome).toEqual({
      wasSelected: false,
      selectedThemeId: "dracula",
      compatibilityError: null,
    });
    expect(callerRef).toBe("dracula");
    expect(steps()).toEqual([
      `delete:${theme.id}`,
      `delete-file:${THEME_FILE}`,
      "themeId=dracula",
    ]);
  });

  it("retains event selection Y when a delete receipt observed X", async () => {
    seed([themeRecord], "everforest");
    const view = await provider();
    const outcome = await removeCustomThemeTransaction(theme);
    // Another window selects Y after the delete and before the refresh.
    themes.state.selected = "dracula";
    themes.state.revision += 1;
    const adopted: string[] = [];

    await reconcileThemeRemovalOutcome(
      theme,
      outcome,
      (id) => adopted.push(id),
      view().refreshThemeAuthority,
    );

    expect(adopted).toEqual(["everforest", "dracula"]);
  });

  it("keeps receipt-proven selection Y on rollback when delete did not change it", async () => {
    seed([themeRecord], "dracula");
    answers.fs_delete = () => {
      throw "file busy";
    };

    const result = removeCustomThemeTransaction(theme);

    await expect(result).rejects.toMatchObject({
      stateKnown: true,
      knownSelectedThemeId: "dracula",
    });
    // Restored, and the selection never asked for: the delete left it be.
    expect(steps()).toEqual([
      `delete:${theme.id}`,
      `delete-file:${THEME_FILE}`,
      `upsert:${theme.id}`,
      "themeId=dracula",
    ]);
    expect(themes.state.records).toEqual([themeRecord]);
    expect(themes.state.selected).toBe("dracula");
  });
});

describe("theme mutation queue", () => {
  it("restores a feed update after the last pending mutation settles", () => {
    const pending = { current: 1 };
    const selected = { current: "theme-x" };
    const latest = { current: "theme-y" };

    completeThemeMutationSelection(pending, selected, latest);

    expect(pending.current).toBe(0);
    expect(selected.current).toBe("theme-y");
  });

  it("reconciles repair from non-mutating refresh and never reselects stale X", async () => {
    seed([], "dracula");
    const view = await provider();
    let selected = "everforest";

    await expect(
      refreshAndAdoptThemeAuthority(view().refreshThemeAuthority, (id) => {
        selected = id;
      }),
    ).resolves.toBe("dracula");

    expect(selected).toBe("dracula");
    expect(steps()).toEqual([]);
  });

  it("stops later mutations after an ambiguous repair failure", async () => {
    garble("repairIds");
    const queue = new ThemeMutationSerialQueue();
    const unknown = vi.fn();
    const laterMutation = vi.fn(async () => undefined);

    await expect(
      queue.enqueue(
        () => repairCustomThemeTransaction().then(() => undefined),
        unknown,
      ),
    ).rejects.toMatchObject({ stateKnown: false });
    await expect(queue.enqueue(laterMutation, unknown)).rejects.toThrow(
      "Theme state is uncertain",
    );

    expect(unknown).toHaveBeenCalledOnce();
    expect(laterMutation).not.toHaveBeenCalled();
    expect(steps()).toEqual(["repairIds:"]);
  });
});
