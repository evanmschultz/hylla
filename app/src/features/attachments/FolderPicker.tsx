/**
 * Chooses a folder in Hylla's own file browser: where one project's new
 * attachments are saved, or which project is open.
 *
 * For attachments it opens at the project's attachments folder inside its
 * `.hylla` folder and shows nothing above it, so a new file can only go there
 * or in a folder below, never loose in the project; the choice is remembered
 * for the project. For a project it opens where the desktop was started and
 * goes up as far as the home folder, and the folder chosen opens as the
 * project on the desktop and the phone alike.
 * Nothing in either can be moved, renamed or deleted; a folder can be made.
 */

import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { AttachmentPlace, HyllaClient } from "@/lib/hylla";
import { HyllaClientError, isTauriRuntime } from "@/lib/hylla";
import { FileExplorer } from "@/modules/explorer/FileExplorer";
import { currentWorkspaceEnv } from "@/modules/workspace";
import Folder01Icon from "@hugeicons/core-free-icons/Folder01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import { homeDir } from "@tauri-apps/api/path";
import { type ReactElement, type ReactNode, useEffect, useState } from "react";
import { folderLabel, ownFolderOf } from "./AddFiles";

/**
 * Whether `folder` is there to browse: `null` while asked, then the answer.
 * A folder not made yet is made by the first save into it, so it is chosen
 * without being browsed.
 */
function useExists(folder: string | null): boolean | null {
  const [exists, setExists] = useState<boolean | null>(null);
  useEffect(() => {
    if (!isTauriRuntime() || folder === null) return;
    let live = true;
    setExists(null);
    invoke("fs_stat", { path: folder, workspace: currentWorkspaceEnv() }).then(
      () => live && setExists(true),
      () => live && setExists(false),
    );
    return () => {
      live = false;
    };
  }, [folder]);
  return exists;
}

/** A refusal's words, as the desktop put them. */
function wordsOf(e: unknown): string {
  return e instanceof HyllaClientError
    ? (e.body?.error ?? e.message)
    : String(e);
}

/**
 * The dialog both choices share: a folder browser from `start`, the folder
 * shown named under it, and the button that uses it.
 */
function FolderChooser({
  testId,
  title,
  description,
  start,
  openAt,
  startFailed = null,
  label,
  shownAs,
  chosenSays,
  pendingNote,
  useLabel,
  onUse,
  extra,
  onCancel,
}: {
  testId: string;
  title: string;
  description: string;
  /**
   * The top of the browser, which it opens at unless `openAt` names a folder
   * below; `null` while it is being found.
   */
  start: string | null;
  /** A folder below `start` the browser opens at, from which it can go up. */
  openAt?: string;
  /**
   * Why there is nowhere to open, said in place of the browser: a folder
   * never found must not read as one still being looked for.
   */
  startFailed?: string | null;
  /** A folder, said short. */
  label: (folder: string) => string;
  /**
   * The folder shown, named short under the browser with its full path
   * beneath; said by `label` alone when absent.
   */
  shownAs?: (folder: string) => string;
  /** Said before the folder shown, under the browser. */
  chosenSays: string;
  /** Said under a folder not made yet. */
  pendingNote: string;
  /** The words on the button that uses the folder shown. */
  useLabel: string;
  /** Uses `folder`; a refusal it throws is said in the dialog. */
  onUse: (folder: string) => Promise<void>;
  /**
   * A further button: `run` runs its action as the main button's runs, its
   * refusal said in the same place, and `busy` holds while either runs.
   */
  extra?: (run: (act: () => Promise<void>) => void, busy: boolean) => ReactNode;
  onCancel: () => void;
}): ReactElement {
  const [shown, setShown] = useState<string | null>(null);
  const folder = shown ?? openAt ?? start;
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // A refusal is about the folder it was given: kept once another is shown,
  // it reads as one about that folder.
  const [problemFor, setProblemFor] = useState(folder);
  if (problemFor !== folder) {
    setProblemFor(folder);
    setProblem(null);
  }
  const exists = useExists(start);

  const run = async (act: () => Promise<void>): Promise<void> => {
    setSaving(true);
    setProblem(null);
    try {
      await act();
    } catch (e) {
      setProblem(wordsOf(e));
    } finally {
      setSaving(false);
    }
  };
  const use = (): void => {
    if (folder !== null) void run(() => onUse(folder));
  };

  return (
    <Dialog open onOpenChange={(open) => !open && onCancel()}>
      <DialogContent
        data-testid={testId}
        className="flex max-h-[85vh] flex-col max-sm:max-w-[calc(100%-1rem)]"
      >
        <DialogHeader className="shrink-0">
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        {/* Sized for a few folders: the attachments folder holds a handful,
            and a tall empty frame reads as something failed to load. */}
        <div
          data-testid="attachment-folder-frame"
          className={
            exists
              ? "flex h-[min(16rem,40vh)] min-h-0 flex-col overflow-hidden rounded-md border"
              : "rounded-md border"
          }
        >
          {!isTauriRuntime() ? (
            // A page outside the app has no way to list the computer's
            // folders; the folder it opens at can still be chosen.
            <p className="p-3 text-body text-muted-foreground">
              The file browser opens in the Hylla app.
            </p>
          ) : startFailed !== null ? (
            <Alert
              variant="destructive"
              data-tone="error"
              role="alert"
              className="border-0"
            >
              <AlertDescription>{startFailed}</AlertDescription>
            </Alert>
          ) : start === null || exists === null ? (
            <p role="status" className="p-3 text-body text-muted-foreground">
              Finding the folder…
            </p>
          ) : exists ? (
            <FileExplorer
              rootPath={start}
              openAt={openAt}
              browseOnly
              // Choosing a folder opens no file.
              onOpenFile={() => {}}
              onFolderShown={setShown}
            />
          ) : (
            // The folder chosen, named in the box itself: a box holding only
            // a note reads as nothing chosen.
            <div
              data-testid="attachment-folder-pending"
              className="flex flex-col gap-1 p-3"
            >
              <p className="flex min-w-0 items-center gap-2 text-body font-bold">
                <HugeiconsIcon
                  icon={Folder01Icon}
                  strokeWidth={2}
                  className="size-4 shrink-0"
                  aria-hidden="true"
                />
                <span className="min-w-0 break-words">{label(start)}</span>
              </p>
              <p className="text-body text-muted-foreground">{pendingNote}</p>
            </div>
          )}
        </div>
        {folder !== null &&
          (shownAs === undefined ? (
            <p
              data-testid="attachment-folder-chosen"
              className="shrink-0 text-body break-words"
            >
              {chosenSays} {label(folder)}
            </p>
          ) : (
            // The name a person knows it by, then its full path on one line
            // of its own, cut short and whole on hover: wrapped, a long path
            // ran a few letters a line on the phone.
            <div
              data-testid="attachment-folder-chosen"
              className="flex min-w-0 shrink-0 flex-col text-body"
            >
              <p className="min-w-0 break-words">
                {chosenSays}{" "}
                <span data-testid={`${testId}-name`} className="font-bold">
                  {shownAs(folder)}
                </span>
              </p>
              <p
                data-testid={`${testId}-path`}
                title={folder}
                className="min-w-0 truncate text-small text-muted-foreground"
              >
                {folder}
              </p>
            </div>
          ))}
        {problem !== null && (
          <Alert variant="destructive" data-tone="error" role="alert">
            <AlertDescription>{problem}</AlertDescription>
          </Alert>
        )}
        <DialogFooter className="shrink-0 flex-wrap gap-2">
          {extra?.((act) => void run(act), saving)}
          <Button
            type="button"
            variant="outline"
            disabled={saving}
            onClick={onCancel}
          >
            Cancel
          </Button>
          <Button
            type="button"
            disabled={saving || folder === null}
            onClick={use}
          >
            {saving ? "Saving…" : useLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export default function FolderPicker({
  client,
  project,
  current,
  onChosen,
  onCancel,
}: {
  client: HyllaClient;
  /** The project's root, which the choice is remembered for. */
  project: string;
  /** Where the project's files go now, when it is known. */
  current: AttachmentPlace | null;
  onChosen: (place: AttachmentPlace) => void;
  onCancel: () => void;
}): ReactElement {
  return (
    <FolderChooser
      testId="attachment-folder-picker"
      title="Where files go"
      description="Choose a folder in this project's .hylla folder. Hylla remembers it."
      start={current?.choose_in ?? ownFolderOf(project)}
      label={(folder) => folderLabel(folder, project)}
      chosenSays="Files will go to"
      pendingNote="Hylla makes this folder when it saves the first file."
      useLabel="Use this folder"
      onUse={async (folder) =>
        onChosen(await client.attachmentPlaceChoose(project, folder))
      }
      extra={(run, busy) =>
        current?.in_repo &&
        current.chosen && (
          <Button
            type="button"
            variant="ghost"
            disabled={busy}
            onClick={() =>
              run(async () =>
                onChosen(await client.attachmentPlaceChoose(project, null)),
              )
            }
          >
            Use the default
          </Button>
        )
      }
      onCancel={onCancel}
    />
  );
}

/**
 * The desktop's home folder by its real path, as its folder browser names
 * folders. Asked of the desktop, the phone's included: the phone forwards
 * the path commands to it.
 */
async function desktopHome(): Promise<string> {
  return invoke<string>("workspace_authorize", {
    path: await homeDir(),
    workspace: currentWorkspaceEnv(),
  });
}

/**
 * Chooses which project is open. It opens where the desktop was started and
 * can go up to the home folder from there, wherever that was; a start
 * outside the home folder opens at home. A folder that is no project Hylla
 * saves files in, such as the home folder or one it cannot write in, is
 * refused in the dialog, in the desktop's words. What is chosen here opens
 * even outside a git repository, because the person chose it.
 */
export function ProjectPicker({
  client,
  onChosen,
  onCancel,
}: {
  client: HyllaClient;
  /** The project now open. */
  onChosen: (project: string) => void;
  onCancel: () => void;
}): ReactElement {
  const [where, setWhere] = useState<{ home: string; at: string } | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let live = true;
    Promise.all([invoke<string>("workspace_current_dir"), desktopHome()]).then(
      ([started, home]) => {
        if (!live) return;
        setWhere({
          home,
          at: started.startsWith(`${home}/`) ? started : home,
        });
      },
      (e: unknown) => {
        console.error("[hylla] the desktop's folders are unknown:", e);
        if (live) {
          setFailed(
            "Hylla could not find a folder to start from. Close this and try again.",
          );
        }
      },
    );
    return () => {
      live = false;
    };
  }, []);
  return (
    <FolderChooser
      testId="project-picker"
      title="Choose a project"
      description="Files you add are saved in the project's .hylla folder. Open the project's folder, then choose it."
      start={where?.home ?? null}
      openAt={where?.at}
      startFailed={failed}
      label={(folder) => folderLabel(folder, null)}
      shownAs={(folder) => folder.slice(folder.lastIndexOf("/") + 1) || folder}
      chosenSays="Project:"
      pendingNote="This folder is not there."
      useLabel="Open this project"
      onUse={async (folder) => {
        const project = await client.openProjectSet(folder, true);
        if (project !== null) onChosen(project);
      }}
      onCancel={onCancel}
    />
  );
}
