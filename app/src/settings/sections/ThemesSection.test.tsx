import { Slider } from "@/components/ui/slider";
import type {
  CustomThemeDeletionReceipt,
  ThemeAuthorityJsonValue,
  ThemeAuthorityMutationResult,
} from "@/modules/theme/customThemes";
import type { Theme } from "@/modules/theme/types";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: vi.fn(),
}));

vi.mock("@/modules/settings/store", () => ({
  EDITOR_THEME_AUTO: "auto",
  EDITOR_THEME_LABELS: {},
  EDITOR_THEME_MODE: {},
  EDITOR_THEMES: [],
  setThemeId: vi.fn(),
  setBackgroundBlur: vi.fn(),
  setBackgroundImageId: vi.fn(),
  setBackgroundKind: vi.fn(),
  setBackgroundOpacity: vi.fn(),
  setEditorTheme: vi.fn(),
}));

vi.mock("@/modules/theme", () => ({ useTheme: vi.fn() }));
vi.mock("@/modules/theme/bgImageStore", () => ({
  deleteBgImage: vi.fn(),
  importBgImageFromFile: vi.fn(),
}));
vi.mock("@/modules/theme/customThemes", async (importOriginal) => {
  const original =
    await importOriginal<typeof import("@/modules/theme/customThemes")>();
  return {
    ...original,
    deleteCustomTheme: vi.fn(),
    repairCustomThemeIdentityConflicts: vi.fn(),
    restoreCustomThemeDeletion: vi.fn(),
    saveCustomTheme: vi.fn(),
    selectAuthoritativeTheme: vi.fn(),
  };
});
vi.mock("@/modules/theme/themeFiles", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/modules/theme/themeFiles")>()),
  emitThemeEdit: vi.fn(),
  themeFilePath: vi.fn(),
}));
vi.mock("@/modules/workspace", () => ({ currentWorkspaceEnv: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: vi.fn(),
  invoke: vi.fn(),
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: vi.fn() }));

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
import { LEGACY_THEME_FILE_EXT } from "@/modules/theme/themeFileExt";

function sliderAttributes(markup: string): string {
  return markup.match(/<span\b([^>]*\brole="slider"[^>]*)>/)?.[1] ?? "";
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

function mutation(
  selectedThemeId: string,
  revision: number,
): ThemeAuthorityMutationResult {
  return {
    status: "committed",
    requestId: "00000000-0000-4000-8000-000000000001",
    revision,
    originalOutcome: "committed",
    repairs: [],
    snapshot: {
      schemaVersion: 1,
      revision,
      replayReceiptCapacity: 256,
      oldestReplayRevision: 1,
      selectedThemeId,
      records: selectedThemeId === theme.id ? [themeRecord] : [],
      usableRecords: selectedThemeId === theme.id ? [theme] : [],
      conflicts: [],
      migrationDiagnostics: [],
    },
  };
}

function deletionReceipt(
  selectedThemeIdBeforeDeletion = theme.id,
  selectedThemeIdObservedInResultSnapshot = "terax-default",
): CustomThemeDeletionReceipt {
  return {
    id: theme.id,
    theme,
    record: themeRecord,
    revision: 2,
    selectedThemeIdBeforeDeletion,
    selectedThemeIdObservedInResultSnapshot,
    resultSnapshotRevision: 2,
  };
}

const receipt = deletionReceipt();

describe("importCustomThemeTransaction", () => {
  it("serially saves, authoritatively selects, then mirrors the preference", async () => {
    const calls: string[] = [];
    const selected = await importCustomThemeTransaction(theme, {
      saveTheme: vi.fn(async () => {
        calls.push("save");
        return mutation("terax-default", 1);
      }),
      selectTheme: vi.fn(async () => {
        calls.push("select");
        return theme.id;
      }),
    });

    expect(selected).toBe(theme.id);
    expect(calls).toEqual(["save", "select"]);
  });

  it("preserves a committed import and stops the queue on unknown selection", async () => {
    const selectTheme = vi.fn(async () => {
      throw new Error("malformed accepted response");
    });
    const result = importCustomThemeTransaction(theme, {
      saveTheme: vi.fn(async () => mutation("terax-default", 1)),
      selectTheme,
    });

    await expect(result).rejects.toMatchObject({
      name: "TransactionError",
      stateKnown: false,
    });
    await expect(result).rejects.toThrow("no destructive rollback");
    expect(selectTheme).toHaveBeenCalledOnce();
  });

  it("does not attempt selection or rollback after an unknown save outcome", async () => {
    const selectTheme = vi.fn();
    const result = importCustomThemeTransaction(theme, {
      saveTheme: vi.fn(async () => {
        throw new Error("malformed save response");
      }),
      selectTheme,
    });

    await expect(result).rejects.toBeInstanceOf(TransactionError);
    await expect(result).rejects.toMatchObject({ stateKnown: false });
    expect(selectTheme).not.toHaveBeenCalled();
  });
});

describe("background transactions", () => {
  const file = new File(["image"], "background.png", { type: "image/png" });

  it("publishes the new reference before deleting the previous image", async () => {
    const calls: string[] = [];
    const result = await importBackgroundTransaction(
      { kind: "image", id: "old" },
      file,
      {
        importImage: vi.fn(async () => {
          calls.push("import");
          return { id: "new", blob: new Blob(["image"]) };
        }),
        setImageId: vi.fn(async (id) => {
          calls.push(`image:${id}`);
        }),
        setKind: vi.fn(async (kind) => {
          calls.push(`kind:${kind}`);
        }),
        deleteImage: vi.fn(async (id) => {
          calls.push(`delete:${id}`);
        }),
      },
    );

    expect(result).toEqual({ kind: "image", id: "new" });
    expect(calls).toEqual(["import", "image:new", "kind:image", "delete:old"]);
  });

  it("restores preferences and reports an orphan when imported-image cleanup fails", async () => {
    const result = importBackgroundTransaction(
      { kind: "image", id: "old" },
      file,
      {
        importImage: vi.fn(async () => ({
          id: "new",
          blob: new Blob(["image"]),
        })),
        setImageId: vi
          .fn()
          .mockResolvedValueOnce(undefined)
          .mockResolvedValueOnce(undefined),
        setKind: vi
          .fn()
          .mockRejectedValueOnce(new Error("kind save failed"))
          .mockResolvedValueOnce(undefined),
        deleteImage: vi.fn(async () => {
          throw new Error("cleanup failed");
        }),
      },
    );

    await expect(result).rejects.toMatchObject({
      stateKnown: true,
      orphanImageIds: ["new"],
    });
  });

  it("restores the previous reference when physical background removal fails", async () => {
    const setKind = vi.fn(async () => undefined);
    const setImageId = vi.fn(async () => undefined);
    const result = removeBackgroundTransaction(
      { kind: "image", id: "old" },
      {
        importImage: vi.fn(),
        setKind,
        setImageId,
        deleteImage: vi.fn(async () => {
          throw new Error("file busy");
        }),
      },
    );

    await expect(result).rejects.toMatchObject({ stateKnown: true });
    expect(setKind.mock.calls).toEqual([["none"], ["image"]]);
    expect(setImageId.mock.calls).toEqual([[null], ["old"]]);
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
    const removeFile = vi.fn();
    const restoreDeletion = vi.fn();
    const result = removeCustomThemeTransaction(theme, {
      deleteTheme: vi.fn(async () => {
        throw new Error("transport response invalid");
      }),
      restoreDeletion,
      selectAuthority: vi.fn(),
      persistSelection: vi.fn(),
      removeFile,
    });

    await expect(result).rejects.toMatchObject({ stateKnown: false });
    expect(removeFile).not.toHaveBeenCalled();
    expect(restoreDeletion).not.toHaveBeenCalled();
  });

  it("restores the exact raw record and authoritative selection when file cleanup fails", async () => {
    const calls: string[] = [];
    const restoreDeletion = vi.fn(async (actual) => {
      calls.push("restore-record");
      expect(actual).toBe(receipt);
    });
    const result = removeCustomThemeTransaction(theme, {
      deleteTheme: vi.fn(async () => {
        calls.push("delete-authority");
        return receipt;
      }),
      removeFile: vi.fn(async () => {
        calls.push("remove-file");
        throw new Error("file busy");
      }),
      restoreDeletion,
      selectAuthority: vi.fn(async (id) => {
        calls.push(`restore-selection:${id}`);
        return mutation(id, 4);
      }),
      persistSelection: vi.fn(async (id) => {
        calls.push(`restore-preference:${id}`);
      }),
    });

    await expect(result).rejects.toMatchObject({
      stateKnown: true,
      knownSelectedThemeId: theme.id,
    });
    expect(calls).toEqual([
      "delete-authority",
      "remove-file",
      "restore-record",
      `restore-selection:${theme.id}`,
      `restore-preference:${theme.id}`,
    ]);
  });

  it("carries the known default selection when only the preference shadow fails", async () => {
    const restoreDeletion = vi.fn();
    const result = removeCustomThemeTransaction(theme, {
      deleteTheme: vi.fn(async () => receipt),
      removeFile: vi.fn(async () => undefined),
      restoreDeletion,
      selectAuthority: vi.fn(),
      persistSelection: vi.fn(async () => {
        throw new Error("preference unavailable");
      }),
    });

    await expect(result).resolves.toEqual({
      wasSelected: true,
      selectedThemeId: "terax-default",
      compatibilityError: "preference unavailable",
    });
    expect(restoreDeletion).not.toHaveBeenCalled();
  });

  it("adopts default before retry and never reselects the deleted id", async () => {
    const outcome = await removeCustomThemeTransaction(theme, {
      deleteTheme: vi.fn(async () => receipt),
      removeFile: vi.fn(async () => undefined),
      restoreDeletion: vi.fn(),
      selectAuthority: vi.fn(),
      persistSelection: vi.fn(async () => {
        throw new Error("preference unavailable");
      }),
    });
    const adopted: string[] = [];
    const reconciled: string[] = [];
    const result = reconcileThemeRemovalOutcome(
      theme,
      outcome,
      (id) => adopted.push(id),
      async () => {
        reconciled.push("refresh");
        throw new Error("reload unavailable");
      },
    );

    expect(adopted).toEqual(["terax-default"]);
    await expect(result).rejects.toMatchObject({ stateKnown: true });
    expect(reconciled).toEqual(["refresh"]);
    expect(reconciled).not.toContain(theme.id);
  });

  it("uses cross-window receipt selection Y instead of stale caller T or default", async () => {
    const authorityReceipt = deletionReceipt("theme-y", "theme-y");
    const persistSelection = vi.fn(async () => undefined);
    const outcome = await removeCustomThemeTransaction(theme, {
      deleteTheme: vi.fn(async () => authorityReceipt),
      removeFile: vi.fn(async () => undefined),
      restoreDeletion: vi.fn(),
      selectAuthority: vi.fn(),
      persistSelection,
    });
    let callerRef = "theme-t";
    const refresh = vi.fn(async () => "theme-y");
    await reconcileThemeRemovalOutcome(
      theme,
      outcome,
      (id) => {
        callerRef = id;
      },
      refresh,
    );

    expect(outcome).toMatchObject({
      wasSelected: false,
      selectedThemeId: "theme-y",
    });
    expect(callerRef).toBe("theme-y");
    expect(persistSelection).toHaveBeenCalledWith("theme-y");
    expect(refresh).toHaveBeenCalledWith();
  });

  it("retains event selection Y when a delete receipt observed X", async () => {
    const authorityReceipt = deletionReceipt("theme-x", "theme-x");
    const outcome = await removeCustomThemeTransaction(theme, {
      deleteTheme: vi.fn(async () => authorityReceipt),
      removeFile: vi.fn(async () => undefined),
      restoreDeletion: vi.fn(),
      selectAuthority: vi.fn(),
      persistSelection: vi.fn(async () => undefined),
    });
    const adopted: string[] = [];
    const refresh = vi.fn(async () => "theme-y");

    await reconcileThemeRemovalOutcome(
      theme,
      outcome,
      (id) => adopted.push(id),
      refresh,
    );

    expect(adopted).toEqual(["theme-x", "theme-y"]);
    expect(refresh).toHaveBeenCalledWith();
  });

  it("keeps receipt-proven selection Y on rollback when delete did not change it", async () => {
    const authorityReceipt = deletionReceipt("theme-y", "theme-y");
    const selectAuthority = vi.fn();
    const persistSelection = vi.fn(async () => undefined);
    const result = removeCustomThemeTransaction(theme, {
      deleteTheme: vi.fn(async () => authorityReceipt),
      removeFile: vi.fn(async () => {
        throw new Error("file busy");
      }),
      restoreDeletion: vi.fn(async () => undefined),
      selectAuthority,
      persistSelection,
    });

    await expect(result).rejects.toMatchObject({
      stateKnown: true,
      knownSelectedThemeId: "theme-y",
    });
    expect(selectAuthority).not.toHaveBeenCalled();
    expect(persistSelection).toHaveBeenCalledWith("theme-y");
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
    let selected = "theme-x";
    const selectTheme = vi.fn();
    const refresh = vi.fn(async () => "theme-y");

    await expect(
      refreshAndAdoptThemeAuthority(refresh, (id) => {
        selected = id;
      }),
    ).resolves.toBe("theme-y");

    expect(selected).toBe("theme-y");
    expect(refresh).toHaveBeenCalledWith();
    expect(selectTheme).not.toHaveBeenCalled();
  });

  it("stops later mutations after an ambiguous repair failure", async () => {
    const queue = new ThemeMutationSerialQueue();
    const unknown = vi.fn();
    const laterMutation = vi.fn(async () => undefined);

    await expect(
      queue.enqueue(
        () =>
          repairCustomThemeTransaction({
            repair: vi.fn(async () => {
              throw new Error("malformed accepted repair response");
            }),
          }).then(() => undefined),
        unknown,
      ),
    ).rejects.toMatchObject({ stateKnown: false });
    await expect(queue.enqueue(laterMutation, unknown)).rejects.toThrow(
      "Theme state is uncertain",
    );

    expect(unknown).toHaveBeenCalledOnce();
    expect(laterMutation).not.toHaveBeenCalled();
  });
});
