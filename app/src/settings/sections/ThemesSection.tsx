import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Slider } from "@/components/ui/slider";
import { dropPointToCss } from "@/lib/dropPoint";
import { LOCAL_KEYS, readLocal, removeLocal } from "@/lib/storageNames";
import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  type BackgroundKind,
  EDITOR_THEME_AUTO,
  EDITOR_THEME_LABELS,
  EDITOR_THEME_MODE,
  EDITOR_THEMES,
  type EditorThemePref,
  setThemeId as persistThemeId,
  setBackgroundBlur,
  setBackgroundImageId,
  setBackgroundKind,
  setBackgroundOpacity,
  setEditorTheme,
} from "@/modules/settings/store";
import { useTheme } from "@/modules/theme";
import {
  deleteBgImage,
  importBgImageFromFile,
} from "@/modules/theme/bgImageStore";
import {
  assertCustomThemeIdNotReserved,
  deleteCustomTheme,
  repairCustomThemeIdentityConflicts,
  restoreCustomThemeDeletion,
  saveCustomTheme,
  selectAuthoritativeTheme,
} from "@/modules/theme/customThemes";
import {
  emitThemeEdit,
  LEGACY_THEME_FILE_EXT,
  THEME_FILE_EXT,
  THEME_IMPORT_ACCEPT,
  themeFilePath,
} from "@/modules/theme/themeFiles";
import { listBuiltinThemes } from "@/modules/theme/themes";
import type { Theme } from "@/modules/theme/types";
import { validateTheme } from "@/modules/theme/validateTheme";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { Edit02Icon, PlusSignIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { SectionHeader } from "../components/SectionHeader";

type BackgroundSnapshot = {
  kind: BackgroundKind;
  id: string | null;
};

type BackgroundTransactionOps = {
  importImage: typeof importBgImageFromFile;
  setKind: typeof setBackgroundKind;
  setImageId: typeof setBackgroundImageId;
  deleteImage: typeof deleteBgImage;
};

type ThemeRemovalOps = {
  persistSelection: typeof persistThemeId;
  deleteTheme: typeof deleteCustomTheme;
  restoreDeletion: typeof restoreCustomThemeDeletion;
  selectAuthority: typeof selectAuthoritativeTheme;
  removeFile: typeof removeThemeFileStrict;
};

type ThemeImportOps = {
  saveTheme: typeof saveCustomTheme;
  selectTheme: (id: string) => Promise<string>;
};

type ThemeRepairOps = {
  repair: typeof repairCustomThemeIdentityConflicts;
};

export type ThemeRemovalOutcome = {
  wasSelected: boolean;
  selectedThemeId: string;
  compatibilityError: string | null;
};

type FileSelection = FileList | readonly File[] | null;
type NativeDropTarget = "theme" | "background";
const MAX_THEME_IMPORT_FILES = 16;
const MAX_THEME_FILE_BYTES = 2 * 1024 * 1024;
const MAX_BACKGROUND_FILE_BYTES = 64 * 1024 * 1024;

/** Mutation failure carrying whether every touched surface was restored. */
export class TransactionError extends Error {
  readonly cause: unknown;
  readonly orphanImageIds: readonly string[];
  readonly stateKnown: boolean;
  readonly knownSelectedThemeId: string | null;

  constructor(
    summary: string,
    original: unknown,
    failures: string[],
    stateKnown: boolean,
    orphanImageIds: readonly string[] = [],
    knownSelectedThemeId: string | null = null,
  ) {
    const detail = errorMessage(original);
    const recovery =
      failures.length > 0 ? ` Recovery failures: ${failures.join("; ")}.` : "";
    super(`${summary}: ${detail}.${recovery}`);
    this.name = "TransactionError";
    this.cause = original;
    this.orphanImageIds = orphanImageIds;
    this.stateKnown = stateKnown;
    this.knownSelectedThemeId = knownSelectedThemeId;
  }
}

/** Serial fail-closed queue used by every conflicting custom-theme action. */
export class ThemeMutationSerialQueue {
  private tail: Promise<void> = Promise.resolve();
  private stateKnown = true;

  enqueue(
    mutation: () => Promise<void>,
    onStateUnknown: () => void = () => undefined,
  ): Promise<void> {
    const run = async () => {
      if (!this.stateKnown) {
        throw new Error(
          "Theme state is uncertain after a failed rollback. Reload settings before retrying.",
        );
      }
      try {
        await mutation();
      } catch (error) {
        if (error instanceof TransactionError && !error.stateKnown) {
          this.stateKnown = false;
          onStateUnknown();
        }
        throw error;
      }
    };
    const queued = this.tail.then(run, run);
    this.tail = queued.catch(() => undefined);
    return queued;
  }
}

export function completeThemeMutationSelection(
  pending: { current: number },
  selected: { current: string },
  latest: { current: string },
): void {
  pending.current -= 1;
  if (pending.current === 0) {
    selected.current = latest.current;
  }
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function rejectedSteps(
  labels: string[],
  results: PromiseSettledResult<unknown>[],
): string[] {
  return results.flatMap((result, index) =>
    result.status === "rejected"
      ? [`${labels[index]} (${errorMessage(result.reason)})`]
      : [],
  );
}

function filenameFromPath(path: string): string {
  return path.split(/[\\/]/).pop() || "dropped-file";
}

export function inferredMimeType(filename: string): string {
  const extension = filename.toLowerCase().split(".").pop();
  const types: Record<string, string> = {
    apng: "image/apng",
    avif: "image/avif",
    bmp: "image/bmp",
    gif: "image/gif",
    heic: "image/heic",
    heif: "image/heif",
    jpeg: "image/jpeg",
    jpg: "image/jpeg",
    json: "application/json",
    png: "image/png",
    svg: "image/svg+xml",
    [THEME_FILE_EXT.slice(1)]: "application/json",
    [LEGACY_THEME_FILE_EXT.slice(1)]: "application/json",
    webp: "image/webp",
  };
  return extension ? (types[extension] ?? "") : "";
}

function fileLimit(target: NativeDropTarget): number {
  return target === "theme" ? MAX_THEME_FILE_BYTES : MAX_BACKGROUND_FILE_BYTES;
}

export function assertBoundedFiles(
  files: readonly File[],
  target: NativeDropTarget,
): void {
  const maxFiles = target === "theme" ? MAX_THEME_IMPORT_FILES : 1;
  if (files.length > maxFiles) {
    throw new Error(
      `${target === "theme" ? "Theme import" : "Background import"} accepts at most ${maxFiles} ${maxFiles === 1 ? "file" : "files"} at a time.`,
    );
  }
  const maxBytes = fileLimit(target);
  for (const file of files) {
    if (file.size > maxBytes) {
      throw new Error(
        `${file.name}: exceeds the ${Math.floor(maxBytes / (1024 * 1024))} MiB ${target} import limit`,
      );
    }
  }
}

export function backgroundOpacityValueText(value: number): string {
  return `${Math.round(value * 100)}%`;
}

export function backgroundBlurValueText(value: number): string {
  const pixels = Math.round(value);
  return `${pixels} ${pixels === 1 ? "pixel" : "pixels"}`;
}

async function readResponseBlobBounded(
  response: Response,
  maxBytes: number,
): Promise<Blob> {
  const header = response.headers.get("content-length");
  if (header !== null) {
    const declared = Number(header);
    if (Number.isFinite(declared) && declared > maxBytes) {
      throw new Error(`file exceeds the ${maxBytes}-byte import limit`);
    }
  }
  if (!response.body) {
    const blob = await response.blob();
    if (blob.size > maxBytes) {
      throw new Error(`file exceeds the ${maxBytes}-byte import limit`);
    }
    return blob;
  }
  const reader = response.body.getReader();
  const chunks: ArrayBuffer[] = [];
  let total = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel();
        throw new Error(`file exceeds the ${maxBytes}-byte import limit`);
      }
      const chunk = new Uint8Array(value.byteLength);
      chunk.set(value);
      chunks.push(chunk.buffer);
    }
  } finally {
    reader.releaseLock();
  }
  return new Blob(chunks, {
    type: response.headers.get("content-type") ?? "",
  });
}

async function fileFromNativePath(
  path: string,
  target: NativeDropTarget,
): Promise<File> {
  const maxBytes = fileLimit(target);
  const stat = await invoke<{ kind: string; size: number }>("fs_stat", {
    path,
    workspace: currentWorkspaceEnv(),
  });
  if (
    stat.kind !== "file" ||
    !Number.isSafeInteger(stat.size) ||
    stat.size < 0
  ) {
    throw new Error("dropped path is not a regular file");
  }
  if (stat.size > maxBytes) {
    throw new Error(`file exceeds the ${maxBytes}-byte import limit`);
  }
  const response = await fetch(convertFileSrc(path));
  if (!response.ok) {
    throw new Error(`could not read dropped file (${response.status})`);
  }
  const blob = await readResponseBlobBounded(response, maxBytes);
  const name = filenameFromPath(path);
  const inferred = inferredMimeType(name);
  const generic =
    !blob.type ||
    blob.type === "application/octet-stream" ||
    blob.type === "text/plain";
  return new File([blob], name, {
    type: generic && inferred ? inferred : blob.type || inferred,
  });
}

function nativeDropTargetAt(
  x: number,
  y: number,
  themeTarget: HTMLElement | null,
  backgroundTarget: HTMLElement | null,
): NativeDropTarget | null {
  const contains = (element: HTMLElement | null) => {
    if (!element) return false;
    const rect = element.getBoundingClientRect();
    return (
      x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom
    );
  };
  if (contains(themeTarget)) return "theme";
  if (contains(backgroundTarget)) return "background";
  return null;
}

async function restoreBackground(
  snapshot: BackgroundSnapshot,
  ops: BackgroundTransactionOps,
): Promise<{ failures: string[]; stateKnown: boolean }> {
  const results = await Promise.allSettled([
    ops.setKind(snapshot.kind),
    ops.setImageId(snapshot.id),
  ]);
  const failures = rejectedSteps(
    ["restore background kind", "restore background image"],
    results,
  );
  return { failures, stateKnown: failures.length === 0 };
}

async function removeThemeFileStrict(id: string): Promise<void> {
  try {
    await invoke("fs_delete", {
      path: await themeFilePath(id),
      workspace: currentWorkspaceEnv(),
    });
  } catch (error) {
    const message = errorMessage(error);
    if (
      /no such file|not found|cannot find the file|os error 2/i.test(message)
    ) {
      return;
    }
    throw error;
  }
}

const backgroundTransactionOps: BackgroundTransactionOps = {
  importImage: importBgImageFromFile,
  setKind: setBackgroundKind,
  setImageId: setBackgroundImageId,
  deleteImage: deleteBgImage,
};

const themeRemovalOps: ThemeRemovalOps = {
  persistSelection: persistThemeId,
  deleteTheme: deleteCustomTheme,
  restoreDeletion: restoreCustomThemeDeletion,
  selectAuthority: selectAuthoritativeTheme,
  removeFile: removeThemeFileStrict,
};

const themeImportOps: ThemeImportOps = {
  saveTheme: saveCustomTheme,
  selectTheme: async (id) => {
    const selection = await selectAuthoritativeTheme(id);
    const selectedThemeId = selection.snapshot.selectedThemeId;
    await persistThemeId(selectedThemeId);
    return selectedThemeId;
  },
};

const themeRepairOps: ThemeRepairOps = {
  repair: repairCustomThemeIdentityConflicts,
};

const BACKGROUND_CLEANUP_LEDGER_KEY = LOCAL_KEYS.backgroundCleanupLedger;
const MAX_CLEANUP_LEDGER_IDS = 1_000;

function validCleanupId(value: unknown): value is string {
  return (
    typeof value === "string" &&
    value.length > 0 &&
    value.length <= 256 &&
    !/[\u0000-\u001f]/.test(value)
  );
}

function loadBackgroundCleanupLedger(): {
  ids: Set<string>;
  error: string | null;
} {
  if (typeof window === "undefined") return { ids: new Set(), error: null };
  try {
    const raw = readLocal(BACKGROUND_CLEANUP_LEDGER_KEY);
    if (raw === null) return { ids: new Set(), error: null };
    const parsed: unknown = JSON.parse(raw);
    if (
      !Array.isArray(parsed) ||
      parsed.length > MAX_CLEANUP_LEDGER_IDS ||
      !parsed.every(validCleanupId)
    ) {
      return {
        ids: new Set(),
        error:
          "The saved background cleanup ledger is invalid. Remove the damaged local setting before importing another background.",
      };
    }
    return { ids: new Set(parsed), error: null };
  } catch (error) {
    return {
      ids: new Set(),
      error: `Could not load the background cleanup ledger: ${errorMessage(error)}`,
    };
  }
}

const backgroundCleanupLedger = loadBackgroundCleanupLedger();
const pendingBackgroundCleanupIds = backgroundCleanupLedger.ids;
let nativeDropEventSequence = 0;

function persistBackgroundCleanupLedger(): string | null {
  if (typeof window === "undefined") {
    return "browser storage is unavailable";
  }
  try {
    if (pendingBackgroundCleanupIds.size === 0) {
      removeLocal(BACKGROUND_CLEANUP_LEDGER_KEY);
    } else {
      window.localStorage.setItem(
        BACKGROUND_CLEANUP_LEDGER_KEY,
        JSON.stringify([...pendingBackgroundCleanupIds].sort()),
      );
    }
    return null;
  } catch (error) {
    return errorMessage(error);
  }
}

function retainBackgroundCleanupId(id: string): string | null {
  if (
    !pendingBackgroundCleanupIds.has(id) &&
    pendingBackgroundCleanupIds.size >= MAX_CLEANUP_LEDGER_IDS
  ) {
    return `cleanup ledger is full at ${MAX_CLEANUP_LEDGER_IDS} entries; ${id} was not recorded`;
  }
  pendingBackgroundCleanupIds.add(id);
  return persistBackgroundCleanupLedger();
}

function releaseBackgroundCleanupId(id: string): string | null {
  pendingBackgroundCleanupIds.delete(id);
  const error = persistBackgroundCleanupLedger();
  if (error) pendingBackgroundCleanupIds.add(id);
  return error;
}

async function retryBackgroundCleanupLedger(
  protectedIds: readonly (string | null)[] = [],
): Promise<string[]> {
  const protectedSet = new Set(protectedIds.filter(validCleanupId));
  const ids = [...pendingBackgroundCleanupIds]
    .filter((id) => !protectedSet.has(id))
    .sort();
  const results = await Promise.allSettled(ids.map((id) => deleteBgImage(id)));
  const failures = rejectedSteps(
    ids.map((id) => `retry unreferenced imported image ${id}`),
    results,
  );
  results.forEach((result, index) => {
    if (result.status !== "fulfilled") return;
    const id = ids[index];
    const ledgerError = releaseBackgroundCleanupId(id);
    if (ledgerError) {
      failures.push(
        `record cleanup of unreferenced imported image ${id} (${ledgerError})`,
      );
    }
  });
  return failures;
}

export async function importBackgroundTransaction(
  snapshot: BackgroundSnapshot,
  file: File,
  ops: BackgroundTransactionOps = backgroundTransactionOps,
): Promise<BackgroundSnapshot> {
  let id: string;
  try {
    ({ id } = await ops.importImage(file));
  } catch (error) {
    throw new TransactionError(
      `Could not import "${file.name}"`,
      error,
      [],
      true,
    );
  }
  try {
    await ops.setImageId(id);
    await ops.setKind("image");
    if (snapshot.id && snapshot.id !== id) {
      await ops.deleteImage(snapshot.id);
    }
    return { kind: "image", id };
  } catch (error) {
    const restored = await restoreBackground(snapshot, ops);
    const failures = [...restored.failures];
    if (restored.stateKnown && id !== snapshot.id) {
      const cleanup = await Promise.allSettled([ops.deleteImage(id)]);
      failures.push(
        ...rejectedSteps([`remove unreferenced imported image ${id}`], cleanup),
      );
      const orphanImageIds =
        cleanup[0]?.status === "rejected" ? [id] : undefined;
      throw new TransactionError(
        `Could not import "${file.name}"`,
        error,
        failures,
        restored.stateKnown,
        orphanImageIds,
      );
    }
    throw new TransactionError(
      `Could not import "${file.name}"`,
      error,
      failures,
      restored.stateKnown,
    );
  }
}

export async function removeBackgroundTransaction(
  snapshot: BackgroundSnapshot,
  ops: BackgroundTransactionOps = backgroundTransactionOps,
): Promise<BackgroundSnapshot> {
  try {
    await ops.setKind("none");
    await ops.setImageId(null);
    if (snapshot.id) {
      await ops.deleteImage(snapshot.id);
    }
    return { kind: "none", id: null };
  } catch (error) {
    const restored = await restoreBackground(snapshot, ops);
    throw new TransactionError(
      "Could not remove the background image",
      error,
      restored.failures,
      restored.stateKnown,
    );
  }
}

/**
 * Removes one unique custom theme authority-first. A failed compatibility-file
 * cleanup restores the exact raw authority record and authoritative selection;
 * it never rewrites unknown file bytes. Unknown authority outcomes stop later
 * queued mutations.
 */
export async function removeCustomThemeTransaction(
  theme: Theme,
  ops: ThemeRemovalOps = themeRemovalOps,
): Promise<ThemeRemovalOutcome> {
  assertCustomThemeIdNotReserved(theme.id);
  let receipt: Awaited<ReturnType<typeof deleteCustomTheme>>;
  try {
    receipt = await ops.deleteTheme(theme.id);
  } catch (error) {
    throw new TransactionError(
      `Could not remove "${theme.name}"`,
      error,
      [
        "authority rollback skipped because the deletion outcome is unknown; compatibility file was not touched",
      ],
      false,
    );
  }
  if (!receipt) {
    throw new TransactionError(
      `Could not remove "${theme.name}"`,
      new Error(`Custom theme "${theme.id}" is no longer available.`),
      [],
      true,
    );
  }
  const selectedThemeIdBeforeDeletion = receipt.selectedThemeIdBeforeDeletion;
  const selectedThemeIdObservedInResultSnapshot =
    receipt.selectedThemeIdObservedInResultSnapshot;
  const wasSelected = selectedThemeIdBeforeDeletion === theme.id;

  try {
    await ops.removeFile(theme.id);
  } catch (error) {
    const failures: string[] = [];
    let authorityKnown = true;
    try {
      await ops.restoreDeletion(receipt);
      if (
        selectedThemeIdBeforeDeletion !==
        selectedThemeIdObservedInResultSnapshot
      ) {
        await ops.selectAuthority(selectedThemeIdBeforeDeletion);
      }
    } catch (restoreError) {
      authorityKnown = false;
      failures.push(
        `restore exact custom theme authority (${errorMessage(restoreError)})`,
      );
    }
    if (authorityKnown) {
      try {
        await ops.persistSelection(selectedThemeIdBeforeDeletion);
      } catch (restoreError) {
        failures.push(
          `restore compatibility selection (${errorMessage(restoreError)})`,
        );
      }
    }
    throw new TransactionError(
      `Could not remove "${theme.name}"`,
      error,
      failures,
      authorityKnown,
      [],
      authorityKnown ? selectedThemeIdBeforeDeletion : null,
    );
  }

  let compatibilityError: string | null = null;
  try {
    await ops.persistSelection(selectedThemeIdObservedInResultSnapshot);
  } catch (error) {
    compatibilityError = errorMessage(error);
  }
  return {
    wasSelected,
    selectedThemeId: selectedThemeIdObservedInResultSnapshot,
    compatibilityError,
  };
}

/**
 * Adopts the known post-delete selection before any asynchronous view
 * reconciliation. A failed reconciliation cannot make the already-published
 * deletion outcome unknown.
 */
export async function reconcileThemeRemovalOutcome(
  theme: Theme,
  outcome: ThemeRemovalOutcome,
  adoptSelectedThemeId: (id: string) => void,
  refresh: () => Promise<string>,
): Promise<void> {
  adoptSelectedThemeId(outcome.selectedThemeId);
  try {
    await refreshAndAdoptThemeAuthority(refresh, adoptSelectedThemeId);
  } catch (error) {
    throw new TransactionError(
      `Removed "${theme.name}", but could not reconcile the authoritative view`,
      error,
      outcome.compatibilityError
        ? [`save compatibility selection (${outcome.compatibilityError})`]
        : [],
      true,
      [],
      outcome.selectedThemeId,
    );
  }
}

export async function refreshAndAdoptThemeAuthority(
  refresh: () => Promise<string>,
  adoptSelectedThemeId: (id: string) => void,
): Promise<string> {
  const selectedThemeId = await refresh();
  adoptSelectedThemeId(selectedThemeId);
  return selectedThemeId;
}

export async function repairCustomThemeTransaction(
  ops: ThemeRepairOps = themeRepairOps,
): Promise<Awaited<ReturnType<typeof repairCustomThemeIdentityConflicts>>> {
  try {
    return await ops.repair();
  } catch (error) {
    throw new TransactionError(
      "Could not repair custom theme ids",
      error,
      ["no rollback attempted because the authority outcome is unknown"],
      false,
    );
  }
}

/**
 * Saves and selects without destructive rollback. Once a durable authority
 * mutation is attempted, an error is treated as an unknown outcome and later
 * queued theme mutations stop until reload.
 */
export async function importCustomThemeTransaction(
  theme: Theme,
  ops: ThemeImportOps = themeImportOps,
): Promise<string> {
  try {
    await ops.saveTheme(theme);
  } catch (error) {
    throw new TransactionError(
      `Could not save imported theme "${theme.name}"`,
      error,
      ["no rollback attempted because the authority outcome is unknown"],
      false,
    );
  }

  try {
    return await ops.selectTheme(theme.id);
  } catch (error) {
    throw new TransactionError(
      `Imported "${theme.name}", but could not select it`,
      error,
      [
        "the imported authority record was preserved; no destructive rollback was attempted",
      ],
      false,
    );
  }
}

export function ThemesSection() {
  const {
    themeId,
    resolvedMode,
    customThemes,
    customThemeConflicts,
    setThemeId,
    refreshThemeAuthority,
  } = useTheme();
  const builtinThemes = listBuiltinThemes();
  const themes = useMemo(
    () => [...builtinThemes, ...customThemes],
    [builtinThemes, customThemes],
  );
  const customIds = useMemo(
    () => new Set(customThemes.map((theme) => theme.id)),
    [customThemes],
  );

  const editorThemePref = usePreferencesStore((s) => s.editorTheme);
  const backgroundKind = usePreferencesStore((s) => s.backgroundKind);
  const backgroundImageId = usePreferencesStore((s) => s.backgroundImageId);
  const backgroundOpacity = usePreferencesStore((s) => s.backgroundOpacity);
  const backgroundBlur = usePreferencesStore((s) => s.backgroundBlur);

  const [importError, setImportError] = useState<string | null>(null);
  const [themeRepairMessage, setThemeRepairMessage] = useState<string | null>(
    null,
  );
  const [bgError, setBgError] = useState<string | null>(
    backgroundCleanupLedger.error,
  );
  const [nativeDropAvailabilityError, setNativeDropAvailabilityError] =
    useState<string | null>(null);
  const [themeToRemove, setThemeToRemove] = useState<Theme | null>(null);
  const [themePendingCount, setThemePendingCount] = useState(0);
  const [themeStateKnown, setThemeStateKnown] = useState(true);
  const [backgroundPendingCount, setBackgroundPendingCount] = useState(0);
  const [backgroundStateKnown, setBackgroundStateKnown] = useState(
    backgroundCleanupLedger.error === null,
  );
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const bgInputRef = useRef<HTMLInputElement | null>(null);
  const themeDropTargetRef = useRef<HTMLButtonElement | null>(null);
  const backgroundDropTargetRef = useRef<HTMLButtonElement | null>(null);
  const selectedThemeIdRef = useRef(themeId);
  const latestThemeIdRef = useRef(themeId);
  latestThemeIdRef.current = themeId;
  const backgroundSnapshotRef = useRef<BackgroundSnapshot>({
    kind: backgroundKind,
    id: backgroundImageId,
  });
  const themeActionRef = useRef(0);
  const themeErrorActionRef = useRef(0);
  const themeErrorOwnerRef = useRef<{
    action: number;
    kind: "content" | "selection";
  } | null>(null);
  const backgroundActionRef = useRef(0);
  const themePendingRef = useRef(0);
  const themeMutationQueueRef = useRef<ThemeMutationSerialQueue | null>(null);
  if (themeMutationQueueRef.current === null) {
    themeMutationQueueRef.current = new ThemeMutationSerialQueue();
  }
  const themeMutationQueue = themeMutationQueueRef.current;
  const themeFilesHandlerRef = useRef<
    (files: FileSelection, action?: number) => Promise<void>
  >(async () => undefined);
  const backgroundFilesHandlerRef = useRef<
    (files: FileSelection, action?: number) => Promise<void>
  >(async () => undefined);
  const backgroundMutationTailRef = useRef<Promise<BackgroundSnapshot | null>>(
    Promise.resolve(backgroundSnapshotRef.current),
  );
  const backgroundPendingRef = useRef(0);
  const backgroundStateKnownRef = useRef(
    backgroundCleanupLedger.error === null,
  );

  const clearThemeError = (action: number, kind: "content" | "selection") => {
    const owner = themeErrorOwnerRef.current;
    if (kind === "content" || owner?.kind === "selection") {
      themeErrorOwnerRef.current = null;
      setImportError(null);
    }
    if (kind === "content") {
      themeErrorActionRef.current = action;
      setThemeRepairMessage(null);
    }
  };

  const publishThemeError = (
    action: number,
    kind: "content" | "selection",
    error: unknown,
  ) => {
    themeErrorOwnerRef.current = { action, kind };
    setImportError(errorMessage(error));
  };

  useLayoutEffect(() => {
    latestThemeIdRef.current = themeId;
    if (themePendingRef.current === 0) {
      selectedThemeIdRef.current = themeId;
    }
  }, [themeId]);

  useLayoutEffect(() => {
    backgroundSnapshotRef.current = {
      kind: backgroundKind,
      id: backgroundImageId,
    };
    if (backgroundPendingRef.current === 0) {
      backgroundMutationTailRef.current = Promise.resolve(
        backgroundSnapshotRef.current,
      );
    }
  }, [backgroundKind, backgroundImageId]);

  const enqueueThemeMutation = (mutation: () => Promise<void>) => {
    themePendingRef.current += 1;
    setThemePendingCount((count) => count + 1);
    const queued = themeMutationQueue.enqueue(mutation, () => {
      setThemeStateKnown(false);
    });
    return queued.finally(() => {
      completeThemeMutationSelection(
        themePendingRef,
        selectedThemeIdRef,
        latestThemeIdRef,
      );
      setThemePendingCount((count) => Math.max(0, count - 1));
    });
  };

  const enqueueBackgroundMutation = useCallback(
    (
      mutation: (snapshot: BackgroundSnapshot) => Promise<BackgroundSnapshot>,
    ) => {
      if (!backgroundStateKnownRef.current) {
        return Promise.reject(
          new Error(
            "Background state is uncertain after a failed rollback. Reload settings before retrying.",
          ),
        );
      }
      backgroundPendingRef.current += 1;
      setBackgroundPendingCount((count) => count + 1);
      let operationError: unknown;
      const queued = backgroundMutationTailRef.current.then(
        async (snapshot) => {
          if (!snapshot) {
            operationError = new Error(
              "Background state is uncertain after a failed rollback. Reload settings before retrying.",
            );
            return null;
          }
          try {
            const currentSnapshot = backgroundSnapshotRef.current;
            const cleanupFailures = await retryBackgroundCleanupLedger([
              snapshot.kind === "image" ? snapshot.id : null,
              currentSnapshot.kind === "image" ? currentSnapshot.id : null,
            ]);
            if (cleanupFailures.length > 0) {
              throw new TransactionError(
                "Could not clean up an unreferenced imported image",
                new Error("background cleanup retry failed"),
                cleanupFailures,
                true,
                [...pendingBackgroundCleanupIds].sort(),
              );
            }
            return await mutation(snapshot);
          } catch (error) {
            operationError = error;
            if (error instanceof TransactionError) {
              const ledgerFailures: string[] = [];
              for (const id of error.orphanImageIds) {
                const ledgerError = retainBackgroundCleanupId(id);
                if (ledgerError) {
                  ledgerFailures.push(
                    `retain unreferenced imported image ${id} (${ledgerError})`,
                  );
                }
              }
              if (ledgerFailures.length > 0) {
                operationError = new TransactionError(
                  "Could not durably retain background cleanup work",
                  error,
                  ledgerFailures,
                  false,
                  error.orphanImageIds,
                );
              }
            }
            const effectiveError = operationError;
            const stateKnown =
              effectiveError instanceof TransactionError &&
              effectiveError.stateKnown;
            if (!stateKnown) {
              backgroundStateKnownRef.current = false;
              setBackgroundStateKnown(false);
            }
            return stateKnown ? snapshot : null;
          }
        },
      );
      backgroundMutationTailRef.current = queued;
      return queued
        .then(() => {
          if (operationError) throw operationError;
        })
        .finally(() => {
          backgroundPendingRef.current -= 1;
          setBackgroundPendingCount((count) => Math.max(0, count - 1));
        });
    },
    [],
  );

  useEffect(() => {
    const action = ++backgroundActionRef.current;
    if (backgroundCleanupLedger.error) {
      backgroundStateKnownRef.current = false;
      setBackgroundStateKnown(false);
      setBgError(backgroundCleanupLedger.error);
      return;
    }
    void enqueueBackgroundMutation(async (snapshot) => snapshot).catch(
      (error: unknown) => {
        if (
          action === backgroundActionRef.current ||
          (error instanceof TransactionError && !error.stateKnown)
        ) {
          setBgError(errorMessage(error));
        }
      },
    );
  }, [enqueueBackgroundMutation]);

  const onCreateTheme = () => {
    void emitThemeEdit({ action: "create" });
    void getCurrentWindow().hide();
  };

  const onEditTheme = (id: string) => {
    void emitThemeEdit({ action: "edit", id });
    void getCurrentWindow().hide();
  };

  const handleThemeFiles = async (
    files: FileSelection,
    requestedAction?: number,
  ) => {
    if (!files || files.length === 0) return;
    const pendingFiles = Array.from(files);
    const action = requestedAction ?? ++themeActionRef.current;
    if (requestedAction !== undefined && action !== themeActionRef.current) {
      return;
    }
    clearThemeError(action, "content");
    try {
      assertBoundedFiles(pendingFiles, "theme");
    } catch (error) {
      publishThemeError(action, "content", error);
      return;
    }
    await enqueueThemeMutation(async () => {
      for (const file of pendingFiles) {
        try {
          const text = await file.text();
          const parsed = JSON.parse(text);
          const result = validateTheme(parsed);
          if (!result.ok) {
            throw new Error(result.error);
          }
          selectedThemeIdRef.current = await importCustomThemeTransaction(
            result.theme,
            { saveTheme: saveCustomTheme, selectTheme: setThemeId },
          );
        } catch (error) {
          if (error instanceof TransactionError) throw error;
          throw new Error(
            `${file.name}: ${
              error instanceof Error ? error.message : "failed to read"
            }`,
          );
        }
      }
    }).catch((error: unknown) => {
      if (
        action === themeErrorActionRef.current ||
        (error instanceof TransactionError && !error.stateKnown)
      ) {
        publishThemeError(action, "content", error);
      }
    });
  };

  const onPickThemeFile = () => fileInputRef.current?.click();

  const onSelectTheme = async (id: string) => {
    const action = ++themeActionRef.current;
    clearThemeError(action, "selection");
    await enqueueThemeMutation(async () => {
      try {
        selectedThemeIdRef.current = await setThemeId(id);
      } catch (error) {
        throw new TransactionError(
          `Could not select theme "${id}"`,
          error,
          [],
          false,
        );
      }
    }).catch((error: unknown) => {
      if (
        action === themeActionRef.current ||
        (error instanceof TransactionError && !error.stateKnown)
      ) {
        publishThemeError(action, "selection", error);
      }
    });
  };

  const onRemoveCustomTheme = async (theme: Theme) => {
    const action = ++themeActionRef.current;
    clearThemeError(action, "content");
    await enqueueThemeMutation(async () => {
      const outcome = await removeCustomThemeTransaction(theme);
      await reconcileThemeRemovalOutcome(
        theme,
        outcome,
        (id) => {
          selectedThemeIdRef.current = id;
        },
        refreshThemeAuthority,
      );
    }).catch(async (error: unknown) => {
      let effectiveError = error;
      if (
        error instanceof TransactionError &&
        error.stateKnown &&
        error.knownSelectedThemeId !== null
      ) {
        selectedThemeIdRef.current = error.knownSelectedThemeId;
        try {
          selectedThemeIdRef.current = await refreshThemeAuthority();
        } catch (refreshError) {
          effectiveError = new TransactionError(
            "Could not reconcile theme authority after rollback",
            error,
            [`reload authoritative selection (${errorMessage(refreshError)})`],
            true,
            [],
            error.knownSelectedThemeId,
          );
        }
      }
      if (
        action === themeErrorActionRef.current ||
        (effectiveError instanceof TransactionError &&
          !effectiveError.stateKnown)
      ) {
        publishThemeError(action, "content", effectiveError);
      }
    });
  };

  const onRepairCustomThemeIds = async () => {
    const action = ++themeActionRef.current;
    clearThemeError(action, "content");
    setThemeRepairMessage(null);
    await enqueueThemeMutation(async () => {
      const result = await repairCustomThemeTransaction();
      try {
        await refreshAndAdoptThemeAuthority(refreshThemeAuthority, (id) => {
          selectedThemeIdRef.current = id;
        });
      } catch (error) {
        throw new TransactionError(
          "Custom theme ids were repaired, but the authoritative view could not be reconciled",
          error,
          [],
          false,
        );
      }
      const detail = result.repairs
        .map(
          (repair) =>
            `record ${repair.index + 1}: "${repair.from}" to "${repair.to}"`,
        )
        .join("; ");
      if (action === themeActionRef.current) {
        setThemeRepairMessage(
          detail
            ? `Repaired custom theme ids without deleting theme data: ${detail}.`
            : "No custom theme identity conflicts remain.",
        );
      }
    }).catch((error: unknown) => {
      if (
        action === themeErrorActionRef.current ||
        (error instanceof TransactionError && !error.stateKnown)
      ) {
        publishThemeError(action, "content", error);
      }
    });
  };

  const onPickBgFile = () => bgInputRef.current?.click();

  const handleBgFiles = async (
    files: FileSelection,
    requestedAction?: number,
  ) => {
    if (!files || files.length === 0) return;
    const pendingFiles = Array.from(files);
    const action = requestedAction ?? ++backgroundActionRef.current;
    if (
      requestedAction !== undefined &&
      action !== backgroundActionRef.current
    ) {
      return;
    }
    setBgError(null);
    try {
      assertBoundedFiles(pendingFiles, "background");
    } catch (error) {
      if (action === backgroundActionRef.current) {
        setBgError(errorMessage(error));
      }
      return;
    }
    const file = pendingFiles[0];
    if (!file.type.startsWith("image/")) {
      if (action === backgroundActionRef.current) {
        setBgError(`${file.name}: not an image`);
      }
      return;
    }
    await enqueueBackgroundMutation(async (snapshot) => {
      return importBackgroundTransaction(snapshot, file);
    }).catch((error: unknown) => {
      if (
        action === backgroundActionRef.current ||
        (error instanceof TransactionError && !error.stateKnown)
      ) {
        setBgError(errorMessage(error));
      }
    });
  };

  const onRemoveBackground = async () => {
    const action = ++backgroundActionRef.current;
    setBgError(null);
    await enqueueBackgroundMutation(async (snapshot) => {
      return removeBackgroundTransaction(snapshot);
    }).catch((error: unknown) => {
      if (
        action === backgroundActionRef.current ||
        (error instanceof TransactionError && !error.stateKnown)
      ) {
        setBgError(errorMessage(error));
      }
    });
  };

  useLayoutEffect(() => {
    themeFilesHandlerRef.current = handleThemeFiles;
    backgroundFilesHandlerRef.current = handleBgFiles;
  });

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    const listener = getCurrentWebview()
      .onDragDropEvent((event) => {
        const payload = event.payload;
        if (disposed || payload.type !== "drop") return;
        const eventSequence = ++nativeDropEventSequence;
        const themeGeneration = themeActionRef.current;
        const backgroundGeneration = backgroundActionRef.current;
        void (async () => {
          let target: NativeDropTarget | null = null;
          let action: number | null = null;
          try {
            const position = dropPointToCss(payload.position);
            target = nativeDropTargetAt(
              position.x,
              position.y,
              themeDropTargetRef.current,
              backgroundDropTargetRef.current,
            );
            if (!target) return;
            const capturedGeneration =
              target === "theme" ? themeGeneration : backgroundGeneration;
            const currentGeneration =
              target === "theme"
                ? themeActionRef.current
                : backgroundActionRef.current;
            if (capturedGeneration !== currentGeneration) return;
            action =
              target === "theme"
                ? ++themeActionRef.current
                : ++backgroundActionRef.current;
            if (target === "theme") {
              themeErrorOwnerRef.current = null;
              themeErrorActionRef.current = action;
              setImportError(null);
            } else {
              setBgError(null);
            }
            const maxPaths = target === "theme" ? MAX_THEME_IMPORT_FILES : 1;
            if (payload.paths.length > maxPaths) {
              throw new Error(
                `${target === "theme" ? "Theme import" : "Background import"} accepts at most ${maxPaths} ${maxPaths === 1 ? "file" : "files"} at a time.`,
              );
            }
            const resolvedTarget: NativeDropTarget =
              target === "theme" ? "theme" : "background";
            const files = await Promise.all(
              payload.paths.map((path) =>
                fileFromNativePath(path, resolvedTarget),
              ),
            );
            if (disposed || eventSequence !== nativeDropEventSequence) return;
            if (target === "theme") {
              if (action !== themeActionRef.current) return;
              await themeFilesHandlerRef.current(files, action);
            } else {
              if (action !== backgroundActionRef.current) return;
              await backgroundFilesHandlerRef.current(files, action);
            }
          } catch (error) {
            if (disposed || eventSequence !== nativeDropEventSequence) return;
            const message = target
              ? `Could not read dropped file: ${errorMessage(error)}`
              : `Could not route dropped file: ${errorMessage(error)}`;
            if (target === "theme" && action === themeActionRef.current) {
              setImportError(message);
            } else if (
              target === "background" &&
              action === backgroundActionRef.current
            ) {
              setBgError(message);
            } else if (!target) {
              // Conversion failed before a target could be resolved. Surface
              // the fallback only in channels untouched since this drop began.
              if (themeGeneration === themeActionRef.current) {
                setImportError(message);
              }
              if (backgroundGeneration === backgroundActionRef.current) {
                setBgError(message);
              }
            }
          }
        })();
      })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch((error: unknown) => {
        if (disposed) return;
        const message = `Native file drop is unavailable: ${errorMessage(error)}. Choose a file instead.`;
        setNativeDropAvailabilityError(message);
      });
    return () => {
      disposed = true;
      unlisten?.();
      void listener;
    };
  }, []);

  const themeControlsDisabled = themePendingCount > 0 || !themeStateKnown;
  const backgroundControlsDisabled =
    backgroundPendingCount > 0 || !backgroundStateKnown;

  return (
    <div className="flex flex-col gap-6">
      <SectionHeader
        title="Themes"
        description="Theme, background image, and customization."
      />
      {nativeDropAvailabilityError ? (
        <div
          role="status"
          data-tone="warning"
          className="rounded-md border border-border/70 bg-muted/40 px-2.5 py-1.5 text-[0.71875rem] text-muted-foreground"
        >
          {nativeDropAvailabilityError}
        </div>
      ) : null}

      <div
        className="flex flex-col gap-2"
        aria-busy={themePendingCount > 0}
        data-setting-title="Theme"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Label>Theme</Label>
          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 gap-1.5 px-2 text-[0.6875rem]"
              onClick={onCreateTheme}
              disabled={themeControlsDisabled}
            >
              <HugeiconsIcon icon={PlusSignIcon} size={11} strokeWidth={2} />
              Create
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 px-2 text-[0.6875rem]"
              onClick={onPickThemeFile}
              disabled={themeControlsDisabled}
            >
              Import .hylla-theme
            </Button>
          </div>
          <input
            ref={fileInputRef}
            type="file"
            aria-label="Import theme file"
            accept={THEME_IMPORT_ACCEPT}
            className="hidden"
            disabled={themeControlsDisabled}
            onChange={(e) => {
              void handleThemeFiles(e.target.files);
              e.target.value = "";
            }}
          />
        </div>
        {importError ? (
          <div
            role="alert"
            data-tone="error"
            className="rounded-md border border-destructive/40 bg-destructive/10 px-2.5 py-1.5 text-[0.71875rem] text-destructive"
          >
            {importError}
          </div>
        ) : null}
        {themeRepairMessage ? (
          <div
            role="status"
            data-tone="success"
            className="rounded-md border border-border/70 bg-muted/40 px-2.5 py-1.5 text-[0.71875rem] text-muted-foreground"
          >
            {themeRepairMessage}
          </div>
        ) : null}
        {customThemeConflicts.length > 0 ? (
          <div
            role="alert"
            data-tone="warning"
            className="flex items-center justify-between gap-3 rounded-md border border-border/70 bg-muted/40 px-2.5 py-1.5 text-[0.71875rem] text-muted-foreground"
          >
            <span>
              Custom theme records are quarantined and inactive:{" "}
              {customThemeConflicts
                .map(
                  (conflict) =>
                    `${conflict.id === undefined ? `record ${(conflict.records[0]?.index ?? 0) + 1}` : `"${conflict.id}"`} (${conflict.reasons.join(" and ")}, ${conflict.records.length} ${conflict.records.length === 1 ? "record" : "records"})`,
                )
                .join("; ")}
              . Repair assigns unique ids without deleting theme data.
            </span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 shrink-0 px-2 text-[0.6875rem]"
              onClick={() => void onRepairCustomThemeIds()}
              disabled={themeControlsDisabled}
            >
              Repair IDs
            </Button>
          </div>
        ) : null}
        <button
          ref={themeDropTargetRef}
          type="button"
          className="flex min-h-10 w-full items-center justify-center rounded-lg border border-dashed border-border/70 px-3 py-2 text-[0.6875rem] text-muted-foreground transition-colors hover:border-border hover:bg-muted/40 hover:text-foreground focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/30"
          onClick={onPickThemeFile}
          disabled={themeControlsDisabled}
          onDragOver={(event) => {
            event.preventDefault();
            event.dataTransfer.dropEffect = "copy";
          }}
          onDrop={(event) => {
            event.preventDefault();
            void handleThemeFiles(event.dataTransfer.files);
          }}
        >
          Drop a .hylla-theme here or choose a file
        </button>
        {/* Two across while a name still reads in each, one once it would not. */}
        <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,max(11rem,calc((100%_-_0.5rem)/2))),1fr))] gap-2">
          {themes.map((t) => {
            const v =
              t.variants[resolvedMode] ?? t.variants.dark ?? t.variants.light;
            const c = v?.colors;
            const swatchBg = c?.background ?? "var(--background)";
            const swatchFg = c?.foreground ?? "var(--foreground)";
            const swatchAccent = c?.primary ?? c?.accent ?? "var(--accent)";
            const swatchMuted = c?.muted ?? "var(--muted)";
            const selected = themeId === t.id;
            const isCustom = customIds.has(t.id);
            return (
              <div
                key={t.id}
                className={cn(
                  "group flex items-center gap-3 rounded-lg border p-2.5 text-left transition-all",
                  selected
                    ? "border-foreground/60 ring-1 ring-foreground/20"
                    : "border-border/60 hover:border-border",
                )}
              >
                <button
                  type="button"
                  aria-pressed={selected}
                  onClick={() => {
                    void onSelectTheme(t.id);
                  }}
                  disabled={themeControlsDisabled}
                  // The name moves below the swatch once it would not fit
                  // beside it whole.
                  className="flex min-w-0 flex-1 flex-wrap items-center gap-3 rounded-md text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/30"
                >
                  <div
                    className="flex h-10 w-14 shrink-0 items-center justify-center gap-1 rounded-md border border-border/40"
                    style={{ background: swatchBg }}
                  >
                    <span
                      className="h-5 w-2 rounded-sm"
                      style={{ background: swatchAccent }}
                    />
                    <span
                      className="h-5 w-2 rounded-sm"
                      style={{ background: swatchFg, opacity: 0.7 }}
                    />
                    <span
                      className="h-5 w-2 rounded-sm"
                      style={{ background: swatchMuted }}
                    />
                  </div>
                  <div className="flex min-w-0 flex-[1_1_5rem] flex-col">
                    {/* The name wraps rather than end early: it is what the
                        card is picked by. */}
                    <span className="text-[0.78125rem] font-medium break-words">
                      {t.name}
                    </span>
                    {t.description ? (
                      <span className="truncate text-[0.6875rem] text-muted-foreground">
                        {t.description}
                      </span>
                    ) : null}
                  </div>
                </button>
                {isCustom ? (
                  <div className="ml-1 flex shrink-0 items-center gap-0.5 opacity-0 transition group-focus-within:opacity-100 group-hover:opacity-100">
                    <button
                      type="button"
                      aria-label={`Edit ${t.name}`}
                      className="inline-flex h-6 w-6 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground"
                      onClick={() => onEditTheme(t.id)}
                      disabled={themeControlsDisabled}
                    >
                      <HugeiconsIcon
                        icon={Edit02Icon}
                        size={12}
                        strokeWidth={1.75}
                      />
                    </button>
                    <button
                      type="button"
                      aria-label={`Remove ${t.name}`}
                      className="inline-flex h-6 w-6 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-destructive"
                      onClick={() => setThemeToRemove(t)}
                      disabled={themeControlsDisabled}
                    >
                      ×
                    </button>
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
      </div>

      <div className="flex flex-col gap-2" data-setting-title="Editor theme">
        {/* The picker moves below its words once both do not fit one line. */}
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
          <div className="flex min-w-0 flex-[1_1_9rem] flex-col">
            <Label>Editor theme</Label>
            <span className="text-[0.6875rem] text-muted-foreground">
              Syntax colors for the code editor. Auto follows the app theme.
            </span>
          </div>
          <Select
            value={editorThemePref}
            onValueChange={(v) => void setEditorTheme(v as EditorThemePref)}
          >
            <SelectTrigger
              size="sm"
              className="h-8 w-44 max-w-full text-[0.75rem]"
              aria-label="Editor theme"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={EDITOR_THEME_AUTO} className="text-[0.75rem]">
                Auto (match app theme)
              </SelectItem>
              <SelectSeparator />
              {[...EDITOR_THEMES]
                .sort(
                  (a, b) =>
                    (EDITOR_THEME_MODE[a] === resolvedMode ? 0 : 1) -
                    (EDITOR_THEME_MODE[b] === resolvedMode ? 0 : 1),
                )
                .map((id) => (
                  <SelectItem
                    key={id}
                    value={id}
                    disabled={EDITOR_THEME_MODE[id] !== resolvedMode}
                    className="text-[0.75rem]"
                  >
                    {EDITOR_THEME_LABELS[id]}
                  </SelectItem>
                ))}
            </SelectContent>
          </Select>
        </div>
      </div>

      <div
        className="flex flex-col gap-2"
        aria-busy={backgroundPendingCount > 0}
        data-setting-title="Background"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Label>Background</Label>
          <div className="flex flex-wrap items-center gap-2">
            {backgroundKind === "image" && backgroundImageId ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-[0.6875rem] text-muted-foreground hover:text-destructive"
                onClick={() => void onRemoveBackground()}
                disabled={backgroundControlsDisabled}
              >
                Remove
              </Button>
            ) : null}
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 px-2 text-[0.6875rem]"
              onClick={onPickBgFile}
              disabled={backgroundControlsDisabled}
            >
              {backgroundKind === "image" ? "Replace image" : "Choose image"}
            </Button>
            <input
              ref={bgInputRef}
              type="file"
              aria-label="Choose background image"
              accept="image/*"
              className="hidden"
              disabled={backgroundControlsDisabled}
              onChange={(e) => {
                void handleBgFiles(e.target.files);
                e.target.value = "";
              }}
            />
          </div>
        </div>
        {bgError ? (
          <div
            role="alert"
            data-tone="error"
            className="rounded-md border border-destructive/40 bg-destructive/10 px-2.5 py-1.5 text-[0.71875rem] text-destructive"
          >
            {bgError}
          </div>
        ) : null}
        <button
          ref={backgroundDropTargetRef}
          type="button"
          className="flex min-h-10 w-full items-center justify-center rounded-lg border border-dashed border-border/70 px-3 py-2 text-[0.6875rem] text-muted-foreground transition-colors hover:border-border hover:bg-muted/40 hover:text-foreground focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/30"
          onClick={onPickBgFile}
          disabled={backgroundControlsDisabled}
          onDragOver={(event) => {
            event.preventDefault();
            event.dataTransfer.dropEffect = "copy";
          }}
          onDrop={(event) => {
            event.preventDefault();
            void handleBgFiles(event.dataTransfer.files);
          }}
        >
          <span className="flex flex-col items-center">
            <span>Drop an image here or choose a file</span>
            <span className="text-[0.625rem]">
              Stored locally; inactive until selected.
            </span>
          </span>
        </button>
        {backgroundKind === "image" && backgroundImageId ? (
          <div className="flex flex-col gap-3 rounded-lg border border-border/60 p-3">
            <div className="flex items-center justify-between gap-3">
              <span className="text-[0.71875rem] text-muted-foreground">
                Opacity
              </span>
              <span className="tabular-nums text-[0.6875rem] text-muted-foreground">
                {backgroundOpacityValueText(backgroundOpacity)}
              </span>
            </div>
            <Slider
              value={[backgroundOpacity]}
              min={0}
              max={1}
              step={0.01}
              thumbAriaLabels={["Background opacity"]}
              thumbAriaValueTexts={[
                backgroundOpacityValueText(backgroundOpacity),
              ]}
              onValueChange={(v) => void setBackgroundOpacity(v[0] ?? 0)}
              disabled={backgroundControlsDisabled}
            />
            <div className="flex items-center justify-between gap-3 pt-1">
              <span className="text-[0.71875rem] text-muted-foreground">
                Blur
              </span>
              <span className="tabular-nums text-[0.6875rem] text-muted-foreground">
                {backgroundBlur}px
              </span>
            </div>
            <Slider
              value={[backgroundBlur]}
              min={0}
              max={64}
              step={1}
              thumbAriaLabels={["Background blur"]}
              thumbAriaValueTexts={[backgroundBlurValueText(backgroundBlur)]}
              onValueChange={(v) => void setBackgroundBlur(v[0] ?? 0)}
              disabled={backgroundControlsDisabled}
            />
          </div>
        ) : null}
      </div>

      <AlertDialog
        open={themeToRemove !== null}
        onOpenChange={(open) => {
          if (!open) setThemeToRemove(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Remove custom theme?</AlertDialogTitle>
            <AlertDialogDescription>
              {themeToRemove
                ? `"${themeToRemove.name}" will be removed from this device.`
                : "This custom theme will be removed from this device."}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={themeControlsDisabled}
              onClick={() => {
                if (themeToRemove) {
                  void onRemoveCustomTheme(themeToRemove);
                }
              }}
            >
              Remove
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

function Label({ children }: { children: React.ReactNode }) {
  return (
    <span className="text-[0.6875rem] font-medium tracking-tight text-muted-foreground">
      {children}
    </span>
  );
}
