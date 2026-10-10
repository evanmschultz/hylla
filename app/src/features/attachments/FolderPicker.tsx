/**
 * Chooses where one project's new attachments are saved, in Hylla's own file
 * browser. It opens at the project's attachments folder inside its `.hylla`
 * folder and shows nothing above it, so a new file can only go there or in a
 * folder below, never loose in the project. Nothing in it can be moved,
 * renamed or deleted; a folder can be made. The choice is remembered for the
 * project.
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
import { Folder01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import { type ReactElement, useEffect, useState } from "react";
import { folderLabel, ownFolderOf } from "./AddFiles";

/**
 * Whether `folder` is there to browse: `null` while asked, then the answer.
 * A folder not made yet is made by the first save into it, so it is chosen
 * without being browsed.
 */
function useExists(folder: string): boolean | null {
  const [exists, setExists] = useState<boolean | null>(null);
  useEffect(() => {
    if (!isTauriRuntime()) return;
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
  const start = current?.choose_in ?? ownFolderOf(project);
  const [folder, setFolder] = useState(start);
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const exists = useExists(start);

  const choose = async (next: string | null): Promise<void> => {
    setSaving(true);
    setProblem(null);
    try {
      onChosen(await client.attachmentPlaceChoose(project, next));
    } catch (e) {
      setProblem(
        e instanceof HyllaClientError
          ? (e.body?.error ?? e.message)
          : String(e),
      );
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog open onOpenChange={(open) => !open && onCancel()}>
      <DialogContent
        data-testid="attachment-folder-picker"
        className="flex max-h-[85vh] flex-col max-sm:max-w-[calc(100%-1rem)]"
      >
        <DialogHeader className="shrink-0">
          <DialogTitle>Where files go</DialogTitle>
          <DialogDescription>
            Choose a folder in this project's .hylla folder. Hylla remembers it.
          </DialogDescription>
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
            <p className="p-3 text-sm text-muted-foreground">
              The file browser opens in the Hylla app.
            </p>
          ) : exists === null ? (
            <p role="status" className="p-3 text-sm text-muted-foreground">
              Finding the folder…
            </p>
          ) : exists ? (
            <FileExplorer
              rootPath={start}
              browseOnly
              // Choosing a folder opens no file.
              onOpenFile={() => {}}
              onFolderShown={setFolder}
            />
          ) : (
            // The folder files will go to, named in the box itself: a box
            // holding only a note reads as nothing chosen.
            <div
              data-testid="attachment-folder-pending"
              className="flex flex-col gap-1 p-3"
            >
              <p className="flex min-w-0 items-center gap-2 text-sm font-medium">
                <HugeiconsIcon
                  icon={Folder01Icon}
                  strokeWidth={2}
                  className="size-4 shrink-0"
                  aria-hidden="true"
                />
                <span className="min-w-0 break-words">
                  {folderLabel(start, project)}
                </span>
              </p>
              <p className="text-sm text-muted-foreground">
                Hylla makes this folder when it saves the first file.
              </p>
            </div>
          )}
        </div>
        <p
          data-testid="attachment-folder-chosen"
          className="shrink-0 text-sm break-words"
        >
          Files will go to {folderLabel(folder, project)}
        </p>
        {problem !== null && (
          <Alert variant="destructive" data-tone="error" role="alert">
            <AlertDescription>{problem}</AlertDescription>
          </Alert>
        )}
        <DialogFooter className="shrink-0 flex-wrap gap-2">
          {current?.in_repo && current.chosen && (
            <Button
              type="button"
              variant="ghost"
              disabled={saving}
              onClick={() => void choose(null)}
            >
              Use the default
            </Button>
          )}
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
            disabled={saving}
            onClick={() => void choose(folder)}
          >
            {saving ? "Saving…" : "Use this folder"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
