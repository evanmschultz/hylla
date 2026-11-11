import type {
  AppCloseBlocker,
  NotSaved,
  QuitReason,
} from "@/app/hooks/useAppCloseGuard";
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
import { Button, focusWithRing } from "@/components/ui/button";
import type { Tab } from "@/modules/tabs";
import { useRef, useState } from "react";

type Props = {
  tabs: Tab[];
  pendingCloseTab: number | null;
  onCancelClose: () => void;
  onConfirmClose: () => void;
  /** Saves the file, then closes it; a save that fails leaves it open. */
  onSaveClose: () => Promise<void>;
  pendingTerminalCloseTab: number | null;
  onCancelTerminalClose: () => void;
  onConfirmTerminalClose: () => void;
  pendingDeleteTabs: number[] | null;
  onCancelDeleteClose: () => void;
  onConfirmDeleteClose: () => void;
  pendingAppClose: AppCloseBlocker | null;
  appCloseError: string | null;
  /** Quit was pressed, and the app is saving before it quits. */
  appCloseSaving: boolean;
  /** What the last Quit could not save; Quit then quits at once. */
  appCloseNotSaved: NotSaved | null;
  onCancelAppClose: () => void;
  onConfirmAppClose: () => void;
};

/**
 * What the Mac's own quit does to the terminals: macOS ends everything, the
 * terminal service included (DL-653 item 2).
 */
const SYSTEM_ENDS: Record<Exclude<QuitReason, "quit">, string> = {
  shutdown: "Shutting down ends your terminals.",
  restart: "Restarting ends your terminals.",
  logout: "Logging out ends your terminals.",
};

/**
 * What a quit does, one line each. A person's quit keeps every terminal
 * running in the terminal service, wherever it was opened, the phone's
 * included (DL-645); only a shell the app holds itself, which no terminal
 * service holds, is said to end. A shutdown, restart or logout ends them all.
 * Unsaved files are said either way.
 */
export function appCloseLines(blocker: AppCloseBlocker): string[] {
  const lines: string[] = [];
  if (blocker.reason !== "quit") {
    lines.push(SYSTEM_ENDS[blocker.reason]);
  } else {
    lines.push(
      "Your terminals keep running in the background.",
      "They come back when you open Hylla again.",
    );
    const ending = blocker.endingTerminals;
    if (ending === 1) lines.push("1 terminal cannot keep running, and ends.");
    if (ending !== null && ending > 1) {
      lines.push(`${ending} terminals cannot keep running, and end.`);
    }
    if (blocker.countError !== undefined) {
      lines.push(
        `Hylla could not check which terminals keep running: ${blocker.countError}`,
      );
    }
  }
  if (blocker.dirtyEditors === 1) {
    lines.push("1 file has unsaved changes. Quitting drops them.");
  }
  if (blocker.dirtyEditors > 1) {
    lines.push(
      `${blocker.dirtyEditors} files have unsaved changes. Quitting drops them.`,
    );
  }
  return lines;
}

/**
 * What a Quit could not save, each thing on its own line with why. Words not
 * on the board are said to be on this device only, and no more: a store that
 * took them is not proof they outlive the quit.
 */
export function QuitNotSaved({ notSaved }: { notSaved: NotSaved }) {
  const { layout, drafts } = notSaved;
  return (
    // A why can carry a file path with no space in it: it breaks anywhere, so
    // it never widens the question past its buttons. A long list scrolls
    // inside its own box, so Cancel and Quit anyway stay on screen; the box
    // takes focus, so a keyboard can scroll it too.
    <div
      role="alert"
      data-tone="error"
      data-testid="quit-not-saved"
      // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must be reachable by keyboard.
      tabIndex={0}
      className="flex max-h-[40vh] min-w-0 flex-col gap-2 overflow-y-auto rounded-md text-body outline-none [overflow-wrap:anywhere] focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
    >
      <p>Hylla did not quit yet. This was not saved:</p>
      <ul className="flex list-disc flex-col gap-2 pl-5">
        {drafts.map((d) => (
          <li key={d.id}>
            <span className="block font-bold">{d.what}.</span>{" "}
            <span className="block">{d.why}</span>
          </li>
        ))}
        {layout !== null && (
          <li>
            <span className="block font-bold">The window layout.</span>{" "}
            <span className="block">{layout}</span>
          </li>
        )}
      </ul>
      {drafts.length > 0 && (
        <p>
          These words are only on this device, and Hylla cannot promise they are
          still here after it quits. To keep them, choose Cancel and copy them.
        </p>
      )}
    </div>
  );
}

/** Confirmation dialogs for closing dirty editors and terminals with live processes. */
export function CloseDialogs({
  tabs,
  pendingCloseTab,
  onCancelClose,
  onConfirmClose,
  onSaveClose,
  pendingTerminalCloseTab,
  onCancelTerminalClose,
  onConfirmTerminalClose,
  pendingDeleteTabs,
  onCancelDeleteClose,
  onConfirmDeleteClose,
  pendingAppClose,
  appCloseError,
  appCloseSaving,
  appCloseNotSaved,
  onCancelAppClose,
  onConfirmAppClose,
}: Props) {
  // Held while the question fades out: the tab is gone by then, and the
  // title must not change under the reader's eye.
  const lastTitle = useRef<string | undefined>(undefined);
  if (pendingCloseTab !== null) {
    lastTitle.current = tabs.find((t) => t.id === pendingCloseTab)?.title;
  }
  const closingTitle = lastTitle.current;
  // Held for the same reason while the quit question fades out.
  const lastAppClose = useRef<AppCloseBlocker | null>(null);
  if (pendingAppClose !== null) lastAppClose.current = pendingAppClose;
  const quitLines = lastAppClose.current
    ? appCloseLines(lastAppClose.current)
    : [];
  const [saving, setSaving] = useState(false);
  return (
    <>
      {/* Closing a file with unsaved changes asks to save or revert
          (DL-456 item 4). Save stays in the question until the save lands:
          a save that fails leaves the file open and the question asked. */}
      <AlertDialog
        open={pendingCloseTab !== null}
        onOpenChange={(open) => !open && onCancelClose()}
      >
        <AlertDialogContent data-testid="close-unsaved-ask">
          <AlertDialogHeader>
            <AlertDialogTitle className="break-words">
              {closingTitle === undefined
                ? "Save changes?"
                : `Save changes to “${closingTitle}”?`}
            </AlertDialogTitle>
            <AlertDialogDescription className="w-full">
              It has changes that are not saved.
              <br />
              Revert drops them.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel onClick={onCancelClose}>
              Cancel
            </AlertDialogCancel>
            <AlertDialogAction variant="outline" onClick={onConfirmClose}>
              Revert
            </AlertDialogAction>
            <Button
              type="button"
              disabled={saving}
              onClick={() => {
                setSaving(true);
                void onSaveClose().finally(() => setSaving(false));
              }}
            >
              {saving ? "Saving…" : "Save"}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={pendingTerminalCloseTab !== null}
        onOpenChange={(open) => !open && onCancelTerminalClose()}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Close Terminal?</AlertDialogTitle>
            <AlertDialogDescription>
              A program is running. Closing this tab ends programs running in
              this terminal.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel onClick={onCancelTerminalClose}>
              Cancel
            </AlertDialogCancel>
            <AlertDialogAction onClick={onConfirmTerminalClose}>
              Close Anyway
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={pendingDeleteTabs !== null}
        onOpenChange={(open) => !open && onCancelDeleteClose()}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Unsaved Changes</AlertDialogTitle>
            <AlertDialogDescription>
              {pendingDeleteTabs?.length === 1
                ? (() => {
                    const title = tabs.find(
                      (t) => t.id === pendingDeleteTabs[0],
                    )?.title;
                    return title
                      ? `"${title}" has unsaved changes. The file has been deleted. Close anyway?`
                      : "This file has unsaved changes. The file has been deleted. Close anyway?";
                  })()
                : `${pendingDeleteTabs?.length ?? 0} files have unsaved changes. They have been deleted. Close all anyway?`}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel onClick={onCancelDeleteClose}>
              Cancel
            </AlertDialogCancel>
            <AlertDialogAction onClick={onConfirmDeleteClose}>
              Close Anyway
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={pendingAppClose !== null}
        onOpenChange={(open) => !open && onCancelAppClose()}
      >
        <AlertDialogContent
          data-testid="quit-ask"
          onOpenAutoFocus={(e) => {
            // The menu and Cmd+Q ask with no keystroke in the page, so the
            // browser draws no ring: Cancel, the safe answer, shows its own.
            e.preventDefault();
            const cancel = (
              e.currentTarget as HTMLElement
            ).querySelector<HTMLElement>("[data-ask-cancel]");
            if (cancel !== null) focusWithRing(cancel);
          }}
        >
          <AlertDialogHeader>
            <AlertDialogTitle>Quit Hylla?</AlertDialogTitle>
            <AlertDialogDescription asChild>
              <div>
                {quitLines.map((line) => (
                  <p key={line}>{line}</p>
                ))}
              </div>
            </AlertDialogDescription>
          </AlertDialogHeader>
          {appCloseNotSaved !== null && (
            <QuitNotSaved notSaved={appCloseNotSaved} />
          )}
          {appCloseError !== null && (
            <p
              role="alert"
              data-tone="error"
              className="min-w-0 text-body [overflow-wrap:anywhere]"
            >
              Hylla did not quit. {appCloseError}
            </p>
          )}
          {/* Said as it happens: the wait is bounded, but a person pressing
              Quit sees nothing close for that long. */}
          <p
            role="status"
            className="text-small text-muted-foreground empty:hidden"
          >
            {appCloseSaving ? "Saving before Hylla quits…" : ""}
          </p>
          <AlertDialogFooter>
            <AlertDialogCancel data-ask-cancel="" onClick={onCancelAppClose}>
              Cancel
            </AlertDialogCancel>
            {/* Never disabled: a disabled button drops the keyboard's focus
                out of the question. A press while saving changes nothing. */}
            <Button aria-disabled={appCloseSaving} onClick={onConfirmAppClose}>
              {appCloseSaving
                ? "Saving…"
                : appCloseNotSaved !== null
                  ? "Quit anyway"
                  : "Quit"}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
