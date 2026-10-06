import { notifyDocumentSaved } from "@/modules/lsp";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  useWorkspaceEnvStore,
  type WorkspaceEnv,
  workspaceScopeKey,
} from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { toast } from "sonner";
import { detectEol, type Eol, normalizeToLf, restoreEol } from "./eol";

type ReadResult =
  | {
      kind: "text";
      content: string;
      size: number;
      mtime: number;
      version: string;
    }
  | { kind: "binary"; size: number }
  | { kind: "toolarge"; size: number; limit: number };

type WriteResult =
  | { status: "saved"; mtime: number; version: string }
  | { status: "version-conflict"; currentVersion: string };

type WriteDisposition = "saved" | "conflict" | "stale" | "failed";

/** What `createFile` did: wrote it, found a file there, or did not write. */
export type CreateResult = "saved" | "exists" | "failed" | "stale";

/** The content version of an empty file: the SHA-256 of no bytes. */
const EMPTY_VERSION =
  "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Mirrors FORCE_MAX_READ_BYTES in src-tauri fs/file.rs.
export const FORCE_READ_LIMIT = 50 * 1024 * 1024;

export type DocumentState =
  | { status: "loading" }
  | { status: "ready"; content: string; size: number }
  | { status: "binary"; size: number }
  | { status: "toolarge"; size: number; limit: number }
  | { status: "error"; message: string };

type Options = {
  path: string;
  onDirtyChange?: (dirty: boolean) => void;
};

type DocumentAuthority = {
  generation: number;
  path: string;
  workspace: WorkspaceEnv;
  workspaceKey: string;
};

type WriteOperation = {
  authority: DocumentAuthority;
  content: string;
  eol: Eol;
};

/** Detaches an operation snapshot from mutable workspace-store objects. */
function cloneWorkspace(workspace: WorkspaceEnv): WorkspaceEnv {
  return workspace.kind === "wsl"
    ? { kind: "wsl", distro: workspace.distro }
    : { kind: "local" };
}

function fileName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

/** One id per file, so repeated failures replace each other instead of stacking. */
function saveErrorToastId(path: string): string {
  return `save-error:${path}`;
}

/** Owns one tab's buffer across clean loads and dirty rename transitions. */
export function useDocument({ path, onDirtyChange }: Options) {
  const [doc, setDoc] = useState<DocumentState>({ status: "loading" });
  const [dirty, setDirty] = useState(false);

  // The focus and window modes run from EditorPane, through format-on-save.
  const autoSave = usePreferencesStore(
    (s) => s.editorAutoSaveMode === "afterDelay",
  );
  const autoSaveDelay = usePreferencesStore((s) => s.editorAutoSaveDelay);
  const workspace = useWorkspaceEnvStore((s) => s.env);
  const workspaceKey = workspaceScopeKey(workspace);

  const savedRef = useRef<string>("");
  const bufferRef = useRef<string>("");
  const eolRef = useRef<Eol>("\n");
  const dirtyRef = useRef(false);
  const diskMtimeRef = useRef<number | null>(null);
  const diskVersionRef = useRef<string | null>(null);
  const loadedGenerationRef = useRef<number | null>(null);
  const authorityRef = useRef<DocumentAuthority | null>(null);
  const generationRef = useRef(0);
  const mountedRef = useRef(false);
  const saveAttemptRef = useRef(0);
  const readSequenceRef = useRef(0);
  const writeSequenceRef = useRef(0);
  const saveQueueRef = useRef<Promise<unknown>>(Promise.resolve());
  const savePendingRef = useRef(0);
  const diskAdoptionGenerationRef = useRef<number | null>(null);
  const autoSaveRef = useRef({ autoSave, autoSaveDelay });
  const onDirtyChangeRef = useRef(onDirtyChange);
  const timeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Reads capture this epoch when dispatched. Any later buffer or disk
  // authority permanently invalidates them, even if dirty/pending state
  // returns to clean before the read resolves.
  const invalidateReadEpoch = useCallback(() => {
    readSequenceRef.current += 1;
  }, []);

  const clearAutoSaveTimer = useCallback(() => {
    if (timeoutRef.current !== null) {
      clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
    }
  }, []);

  const publishDirty = useCallback((next: boolean) => {
    dirtyRef.current = next;
    setDirty(next);
  }, []);

  const isCurrent = useCallback(
    (authority: DocumentAuthority): boolean =>
      mountedRef.current &&
      authorityRef.current?.generation === authority.generation,
    [],
  );

  const snapshotAuthority = useCallback((): DocumentAuthority | null => {
    const authority = authorityRef.current;
    if (!authority) return null;
    return {
      ...authority,
      workspace: cloneWorkspace(authority.workspace),
    };
  }, []);

  const snapshotWrite = useCallback(
    (authority: DocumentAuthority): WriteOperation => ({
      authority,
      content: bufferRef.current,
      eol: eolRef.current,
    }),
    [],
  );

  // Rendered values become operational authority only after React commits.
  useLayoutEffect(() => {
    autoSaveRef.current = { autoSave, autoSaveDelay };
    onDirtyChangeRef.current = onDirtyChange;
  }, [autoSave, autoSaveDelay, onDirtyChange]);

  useEffect(() => {
    onDirtyChangeRef.current?.(dirty);
  }, [dirty]);

  const forceRef = useRef(false);

  const adoptRead = useCallback(
    (res: ReadResult, skipIfUnchanged = false) => {
      if (res.kind === "text") {
        eolRef.current = detectEol(res.content);
        diskMtimeRef.current = res.mtime;
        diskVersionRef.current = res.version;
        const content = normalizeToLf(res.content);
        if (skipIfUnchanged && content === savedRef.current) return;
        savedRef.current = content;
        bufferRef.current = content;
        publishDirty(false);
        setDoc({ status: "ready", content, size: res.size });
      } else if (res.kind === "binary") {
        savedRef.current = "";
        bufferRef.current = "";
        diskMtimeRef.current = null;
        diskVersionRef.current = null;
        publishDirty(false);
        setDoc({ status: "binary", size: res.size });
      } else if (res.kind === "toolarge") {
        savedRef.current = "";
        bufferRef.current = "";
        diskMtimeRef.current = null;
        diskVersionRef.current = null;
        publishDirty(false);
        setDoc({ status: "toolarge", size: res.size, limit: res.limit });
      }
    },
    [publishDirty],
  );

  const readFromDisk = useCallback(
    (authority: DocumentAuthority, force: boolean) =>
      invoke<ReadResult>("fs_read_file", {
        path: authority.path,
        workspace: authority.workspace,
        force,
      }),
    [],
  );

  const loadFromDisk = useCallback(
    (authority: DocumentAuthority, force: boolean) => {
      const readSequence = ++readSequenceRef.current;
      void readFromDisk(authority, force)
        .then((res) => {
          if (
            !isCurrent(authority) ||
            readSequence !== readSequenceRef.current
          ) {
            return;
          }
          loadedGenerationRef.current = authority.generation;
          adoptRead(res);
        })
        .catch((e) => {
          if (
            !isCurrent(authority) ||
            readSequence !== readSequenceRef.current
          ) {
            return;
          }
          setDoc({ status: "error", message: String(e) });
        });
    },
    [adoptRead, isCurrent, readFromDisk],
  );

  useLayoutEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      generationRef.current += 1;
      authorityRef.current = null;
      clearAutoSaveTimer();
    };
  }, [clearAutoSaveTimer]);

  useLayoutEffect(() => {
    const previous = authorityRef.current;
    if (previous?.path === path && previous.workspaceKey === workspaceKey) {
      return;
    }

    clearAutoSaveTimer();
    saveAttemptRef.current += 1;
    diskAdoptionGenerationRef.current = null;
    const authority: DocumentAuthority = {
      generation: ++generationRef.current,
      path,
      workspace: cloneWorkspace(workspace),
      workspaceKey,
    };
    authorityRef.current = authority;

    // A path/workspace transition of a dirty tab is a logical rename: retain
    // the buffer and saved baseline, but route all future work to new authority.
    if (previous && dirtyRef.current) {
      loadedGenerationRef.current = authority.generation;
      return;
    }

    forceRef.current = false;
    loadedGenerationRef.current = null;
    diskMtimeRef.current = null;
    diskVersionRef.current = null;
    savedRef.current = "";
    bufferRef.current = "";
    publishDirty(false);
    setDoc({ status: "loading" });
    loadFromDisk(authority, false);
  }, [
    clearAutoSaveTimer,
    loadFromDisk,
    path,
    publishDirty,
    workspace,
    workspaceKey,
  ]);

  const openAnyway = useCallback(() => {
    const authority = snapshotAuthority();
    if (!authority || !isCurrent(authority)) return;
    forceRef.current = true;
    loadedGenerationRef.current = null;
    setDoc({ status: "loading" });
    loadFromDisk(authority, true);
  }, [isCurrent, loadFromDisk, snapshotAuthority]);

  /**
   * Writes `content` as a new file where this document failed to load, then
   * loads it. A file that is there, however unreadable, is never written
   * over: the file is created only if absent, and filled only while it is
   * still the empty file just created.
   */
  const createFile = useCallback(
    async (content: string): Promise<CreateResult> => {
      const authority = snapshotAuthority();
      if (
        !authority ||
        !isCurrent(authority) ||
        loadedGenerationRef.current === authority.generation
      ) {
        return "stale";
      }
      const { path: target, workspace: where } = authority;
      const reloadWith = (result: CreateResult): CreateResult => {
        if (!isCurrent(authority)) return "stale";
        setDoc({ status: "loading" });
        loadFromDisk(authority, forceRef.current);
        return result;
      };
      const fail = (error: unknown): CreateResult => {
        if (!isCurrent(authority)) return "stale";
        toast.error(`Couldn't save ${fileName(target)}`, {
          id: saveErrorToastId(target),
          description: String(error),
        });
        return "failed";
      };
      try {
        await invoke("fs_create_file", { path: target, workspace: where });
      } catch (createError) {
        // Only a stat that answers proves the refusal was a file being there;
        // any other refusal is said as it came.
        const there = await invoke("fs_stat", {
          path: target,
          workspace: where,
        }).then(
          () => true,
          () => false,
        );
        return there ? reloadWith("exists") : fail(createError);
      }
      let written: WriteResult;
      try {
        written = await invoke<WriteResult>("fs_write_file", {
          path: target,
          content,
          workspace: where,
          source: "editor",
          requireExisting: true,
          expectedVersion: EMPTY_VERSION,
        });
      } catch (error) {
        return fail(error);
      }
      if (written.status === "version-conflict") return reloadWith("exists");
      toast.dismiss(saveErrorToastId(target));
      return reloadWith("saved");
    },
    [isCurrent, loadFromDisk, snapshotAuthority],
  );

  const reload = useCallback((): boolean => {
    const authority = snapshotAuthority();
    if (
      !authority ||
      !isCurrent(authority) ||
      loadedGenerationRef.current !== authority.generation ||
      dirtyRef.current ||
      savePendingRef.current !== 0
    ) {
      return false;
    }
    const readSequence = ++readSequenceRef.current;
    void readFromDisk(authority, forceRef.current)
      .then((res) => {
        if (
          !isCurrent(authority) ||
          readSequence !== readSequenceRef.current ||
          dirtyRef.current ||
          savePendingRef.current !== 0
        ) {
          return;
        }
        adoptRead(res, true);
      })
      .catch((e) => {
        if (isCurrent(authority) && readSequence === readSequenceRef.current) {
          console.warn("[editor] reload failed", authority.path, e);
        }
      });
    return true;
  }, [adoptRead, isCurrent, readFromDisk, snapshotAuthority]);

  const scheduleAutoSave = useCallback(
    (
      authority: DocumentAuthority,
      runSave: (authority: DocumentAuthority) => Promise<boolean>,
    ) => {
      const { autoSave: active, autoSaveDelay: delay } = autoSaveRef.current;
      if (!active || !dirtyRef.current || timeoutRef.current !== null) return;
      const timer = setTimeout(() => {
        if (timeoutRef.current === timer) timeoutRef.current = null;
        if (
          !isCurrent(authority) ||
          !autoSaveRef.current.autoSave ||
          !dirtyRef.current
        ) {
          return;
        }
        void runSave(authority).catch((e) => console.error("[autosave]", e));
      }, delay);
      timeoutRef.current = timer;
    },
    [isCurrent],
  );

  const writeToDisk = useCallback(
    async (
      operation: WriteOperation,
      expectedVersion: string | null,
    ): Promise<WriteDisposition> => {
      if (!isCurrent(operation.authority)) return "stale";
      const writeSequence = ++writeSequenceRef.current;
      let result: WriteResult;
      try {
        result = await invoke<WriteResult>("fs_write_file", {
          path: operation.authority.path,
          content: restoreEol(operation.content, operation.eol),
          workspace: operation.authority.workspace,
          source: "editor",
          requireExisting: true,
          expectedVersion,
        });
      } catch (error) {
        if (!isCurrent(operation.authority)) return "stale";
        // Every save path lands here, so no caller can drop the failure.
        const { path } = operation.authority;
        toast.error(`Couldn't save ${fileName(path)}`, {
          id: saveErrorToastId(path),
          description: String(error),
        });
        return "failed";
      }
      if (
        !isCurrent(operation.authority) ||
        writeSequence !== writeSequenceRef.current
      ) {
        return "stale";
      }
      if (result.status === "version-conflict") {
        return "conflict";
      }
      diskMtimeRef.current = result.mtime;
      diskVersionRef.current = result.version;
      savedRef.current = operation.content;
      // Edits typed while the write was in flight must stay dirty.
      publishDirty(bufferRef.current !== operation.content);
      toast.dismiss(saveErrorToastId(operation.authority.path));
      notifyDocumentSaved(operation.authority.path);
      return "saved";
    },
    [isCurrent, publishDirty],
  );

  const enqueueSave = useCallback(
    (operation: () => Promise<boolean>): Promise<boolean> => {
      savePendingRef.current += 1;
      const queued = saveQueueRef.current.then(operation);
      // A failed operation must not poison later queued saves.
      saveQueueRef.current = queued.catch(() => undefined);
      return queued.finally(() => {
        savePendingRef.current -= 1;
      });
    },
    [],
  );

  // False when the write was withheld because the file changed on disk.
  // Expected versions are resolved only when each queued save runs, so every
  // successor compares against the version installed by its predecessor.
  const saveNow = useCallback(
    function saveNow(authority: DocumentAuthority): Promise<boolean> {
      invalidateReadEpoch();
      const attempt = ++saveAttemptRef.current;
      const operation = snapshotWrite(authority);
      return enqueueSave(async () => {
        const publishConflict = () => {
          const name = fileName(authority.path);
          toast.warning("File changed on disk", {
            id: `save-conflict:${authority.path}`,
            description: `${name} was modified by another program while you had unsaved changes. Overwrite to keep your version.`,
            action: {
              label: "Overwrite",
              onClick: () => {
                if (!isCurrent(authority)) return;
                saveAttemptRef.current += 1;
                const overwrite = snapshotWrite(authority);
                void enqueueSave(async () => {
                  if (!isCurrent(authority)) return false;
                  const disposition = await writeToDisk(overwrite, null);
                  if (disposition === "saved" && isCurrent(authority)) {
                    scheduleAutoSave(authority, saveNow);
                    return true;
                  }
                  return false;
                }).catch((error) => console.error("[save]", error));
              },
            },
          });
        };
        if (
          !isCurrent(authority) ||
          loadedGenerationRef.current !== authority.generation ||
          attempt !== saveAttemptRef.current
        ) {
          return false;
        }

        let expectedVersion = diskVersionRef.current;
        if (expectedVersion === null) {
          let current: ReadResult;
          try {
            current = await readFromDisk(authority, forceRef.current);
          } catch (error) {
            if (isCurrent(authority) && attempt === saveAttemptRef.current) {
              toast.error("Unable to verify file on disk", {
                id: `save-verify-error:${authority.path}`,
                description: String(error),
              });
            }
            return false;
          }
          if (!isCurrent(authority) || attempt !== saveAttemptRef.current) {
            return false;
          }
          const savedDiskText = restoreEol(savedRef.current, eolRef.current);
          if (current.kind !== "text" || current.content !== savedDiskText) {
            publishConflict();
            return false;
          }
          diskMtimeRef.current = current.mtime;
          diskVersionRef.current = current.version;
          expectedVersion = current.version;
        }
        if (!isCurrent(authority) || attempt !== saveAttemptRef.current) {
          return false;
        }
        const disposition = await writeToDisk(operation, expectedVersion);
        if (disposition === "conflict") {
          if (isCurrent(authority) && attempt === saveAttemptRef.current) {
            publishConflict();
          }
          return false;
        }
        // The write still installs its mtime/baseline for the queued successor,
        // but only the newest attempt may authorize post-save side effects.
        const isLatest = attempt === saveAttemptRef.current;
        if (disposition === "saved" && isLatest && isCurrent(authority)) {
          scheduleAutoSave(authority, saveNow);
        }
        return disposition === "saved" && isLatest;
      });
    },
    [
      enqueueSave,
      invalidateReadEpoch,
      isCurrent,
      readFromDisk,
      scheduleAutoSave,
      snapshotWrite,
      writeToDisk,
    ],
  );

  const save = useCallback(async (): Promise<boolean> => {
    clearAutoSaveTimer();
    const authority = snapshotAuthority();
    if (
      !authority ||
      !isCurrent(authority) ||
      loadedGenerationRef.current !== authority.generation
    ) {
      return false;
    }
    invalidateReadEpoch();
    if (
      bufferRef.current === savedRef.current &&
      savePendingRef.current === 0
    ) {
      diskAdoptionGenerationRef.current = authority.generation;
      return true;
    }
    const saved = await saveNow(authority);
    if (saved && isCurrent(authority)) {
      diskAdoptionGenerationRef.current = authority.generation;
    }
    return saved;
  }, [
    clearAutoSaveTimer,
    invalidateReadEpoch,
    isCurrent,
    saveNow,
    snapshotAuthority,
  ]);

  // Adopt externally formatted disk content as the saved baseline before the
  // matching editor dispatch lands, so the buffer never flashes dirty. The
  // formatter read-back does not carry a version, so the next save must
  // re-read and verify the exact formatted bytes before writing.
  // Returns the LF-normalized text the caller should dispatch.
  const adoptDiskText = useCallback(
    (diskText: string, mtime: number): string => {
      const authority = authorityRef.current;
      if (
        !authority ||
        !isCurrent(authority) ||
        loadedGenerationRef.current !== authority.generation ||
        diskAdoptionGenerationRef.current !== authority.generation
      ) {
        return bufferRef.current;
      }
      invalidateReadEpoch();
      diskAdoptionGenerationRef.current = null;
      eolRef.current = detectEol(diskText);
      diskMtimeRef.current = mtime;
      // The formatter read-back currently carries no version. Never retain the
      // pre-format authority: the next save re-reads exact text plus version.
      diskVersionRef.current = null;
      const content = normalizeToLf(diskText);
      savedRef.current = content;
      publishDirty(bufferRef.current !== content);
      return content;
    },
    [invalidateReadEpoch, isCurrent, publishDirty],
  );

  const onChange = useCallback(
    (next: string) => {
      const authority = snapshotAuthority();
      if (
        !authority ||
        !isCurrent(authority) ||
        loadedGenerationRef.current !== authority.generation
      ) {
        return;
      }
      invalidateReadEpoch();
      bufferRef.current = next;
      const isDirty = next !== savedRef.current;
      publishDirty(isDirty);

      clearAutoSaveTimer();
      scheduleAutoSave(authority, saveNow);
    },
    [
      clearAutoSaveTimer,
      invalidateReadEpoch,
      isCurrent,
      publishDirty,
      saveNow,
      scheduleAutoSave,
      snapshotAuthority,
    ],
  );

  // Synchronous: a trigger right after an edit must not read the last render.
  // An in-flight write counts: it can land bytes the buffer no longer holds.
  const needsSave = useCallback(
    () => dirtyRef.current || savePendingRef.current !== 0,
    [],
  );

  return {
    doc,
    dirty,
    needsSave,
    onChange,
    save,
    reload,
    adoptDiskText,
    openAnyway,
    createFile,
  };
}
