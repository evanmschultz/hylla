/**
 * Chooses where one project's new attachments are saved, in Hylla's own file
 * browser: the explorer, rooted at the project, where a folder can also be
 * made. The choice is remembered for the project.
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
import { type ReactElement, useState } from "react";

/** `folder` named from the project, which the person is looking at. */
function shown(folder: string, project: string): string {
  const name = project.slice(project.lastIndexOf("/") + 1);
  if (folder === project) return name;
  return folder.startsWith(`${project}/`)
    ? `${name}/${folder.slice(project.length + 1)}`
    : folder;
}

export default function FolderPicker({
  client,
  project,
  current,
  onChosen,
  onCancel,
}: {
  client: HyllaClient;
  /** The project's root, where the browser starts. */
  project: string;
  /** Where the project's files go now, when it has a place. */
  current: AttachmentPlace | null;
  onChosen: (place: AttachmentPlace) => void;
  onCancel: () => void;
}): ReactElement {
  const [folder, setFolder] = useState(project);
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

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
        className="flex h-[min(36rem,85vh)] flex-col max-sm:max-w-[calc(100%-1rem)]"
      >
        <DialogHeader className="shrink-0">
          <DialogTitle>Where files go</DialogTitle>
          <DialogDescription>
            Choose a folder for this project's new files. Hylla remembers it.
          </DialogDescription>
        </DialogHeader>
        <div className="min-h-0 flex-1 overflow-hidden rounded-md border">
          {isTauriRuntime() ? (
            <FileExplorer
              rootPath={project}
              // Choosing a folder opens no file.
              onOpenFile={() => {}}
              onFolderShown={setFolder}
            />
          ) : (
            // A page outside the app has no way to list the computer's
            // folders; the project's own folder can still be chosen.
            <p className="p-3 text-sm text-muted-foreground">
              The file browser opens in the Hylla app.
            </p>
          )}
        </div>
        <p
          data-testid="attachment-folder-chosen"
          className="shrink-0 text-sm break-words"
        >
          Files will go to {shown(folder, project)}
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
