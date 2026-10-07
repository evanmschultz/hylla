/**
 * The one way a dragged file or folder is moved. A folder asks first, naming
 * where it is and where it would go in full, because a folder holds work the
 * person cannot see from its name. Every move then offers Undo, and a move
 * that did not happen says why.
 *
 * What happened is said inside the file list, not in a passing notice: on the
 * phone the list is in a drawer that covers the rest of the screen, and a
 * notice drawn outside it could be seen but not tapped.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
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
  type ReactElement,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { joinPath, type MoveOutcome } from "./lib/useFileTree";

/**
 * How long Undo stays offered after a move: long enough to read two full
 * paths and reach the button, on a phone too.
 */
export const UNDO_MS = 10_000;

type Move = (from: string, toDir: string) => Promise<MoveOutcome>;

/** What the list says after a move: done, with Undo, or not done, and why. */
type Notice =
  | { kind: "moved"; name: string; from: string; to: string; back: boolean }
  | { kind: "failed"; title: string; reason: string };

function nameOf(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

function folderOf(path: string): string {
  const at = path.lastIndexOf("/");
  return at > 0 ? path.slice(0, at) : "/";
}

/** Two full paths, each on its own line, wrapped anywhere rather than cut. */
function FromTo({ from, to }: { from: string; to: string }): ReactElement {
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-2 gap-y-1 text-left">
      <dt className="font-medium text-foreground">From</dt>
      <dd className="wrap-anywhere">{from}</dd>
      <dt className="font-medium text-foreground">To</dt>
      <dd className="wrap-anywhere">{to}</dd>
    </dl>
  );
}

export function useConfirmedMove({
  move,
  isDir,
  touch,
}: {
  move: Move;
  /** Whether a path on screen is a folder; a folder asks first. */
  isDir: (path: string) => boolean | undefined;
  /** A finger's buttons are a finger's size. */
  touch: boolean;
}): {
  request: (from: string, toDir: string) => void;
  dialog: ReactElement;
  notice: ReactElement;
} {
  const [asking, setAsking] = useState<{ from: string; toDir: string } | null>(
    null,
  );
  const [notice, setNotice] = useState<Notice | null>(null);
  const [undoing, setUndoing] = useState(false);
  // Read when the person answers, which can be after the list has changed.
  const latest = useRef({ move, isDir });
  latest.current = { move, isDir };

  // A done move offers Undo for a while; a failure stays until dismissed.
  useEffect(() => {
    if (notice?.kind !== "moved") return;
    const id = window.setTimeout(() => setNotice(null), UNDO_MS);
    return () => window.clearTimeout(id);
  }, [notice]);

  const run = useCallback(async (from: string, toDir: string) => {
    const done = await latest.current.move(from, toDir);
    const name = nameOf(from);
    setNotice(
      done.moved
        ? { kind: "moved", name, from: done.from, to: done.to, back: false }
        : {
            kind: "failed",
            title: `${name} was not moved`,
            reason: done.reason,
          },
    );
  }, []);

  const undo = useCallback(async (moved: { from: string; to: string }) => {
    const name = nameOf(moved.from);
    setUndoing(true);
    try {
      const back = await latest.current.move(moved.to, folderOf(moved.from));
      setNotice(
        back.moved
          ? { kind: "moved", name, from: back.from, to: back.to, back: true }
          : {
              kind: "failed",
              title: `${name} was not moved back`,
              reason: back.reason,
            },
      );
    } finally {
      setUndoing(false);
    }
  }, []);

  const request = useCallback(
    (from: string, toDir: string) => {
      if (latest.current.isDir(from) === true) setAsking({ from, toDir });
      else void run(from, toDir);
    },
    [run],
  );

  const size = touch ? "touch" : "default";
  const dialog = (
    <AlertDialog
      open={asking !== null}
      onOpenChange={(open) => {
        if (!open) setAsking(null);
      }}
    >
      <AlertDialogContent data-testid="explorer-move-confirm">
        <AlertDialogHeader>
          <AlertDialogTitle>Move this folder?</AlertDialogTitle>
          <AlertDialogDescription asChild>
            <div>
              {asking ? (
                <FromTo
                  from={asking.from}
                  to={joinPath(asking.toDir, nameOf(asking.from))}
                />
              ) : null}
            </div>
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          {/* An alert dialog opens with focus here, so Enter keeps the
              folder where it is. */}
          <AlertDialogCancel size={size}>Cancel</AlertDialogCancel>
          <AlertDialogAction
            size={size}
            onClick={() => {
              if (asking) void run(asking.from, asking.toDir);
            }}
          >
            Move folder
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );

  const small = touch ? "touch" : "sm";
  const shown = notice ? (
    <Alert
      variant={notice.kind === "failed" ? "destructive" : "default"}
      data-tone={notice.kind === "failed" ? "error" : undefined}
      // A failure is said at once; a done move waits its turn in the
      // polite region around it.
      role={notice.kind === "failed" ? "alert" : undefined}
      className="w-auto"
    >
      <AlertTitle>
        {notice.kind === "failed"
          ? notice.title
          : `Moved ${notice.name}${notice.back ? " back" : ""}`}
      </AlertTitle>
      <AlertDescription>
        {notice.kind === "failed" ? (
          notice.reason
        ) : (
          <FromTo from={notice.from} to={notice.to} />
        )}
      </AlertDescription>
      <div className="mt-2 flex flex-wrap gap-2">
        {notice.kind === "moved" && !notice.back ? (
          <Button
            type="button"
            variant="outline"
            size={small}
            disabled={undoing}
            onClick={() => void undo(notice)}
          >
            Undo
          </Button>
        ) : null}
        <Button
          type="button"
          variant="ghost"
          size={small}
          onClick={() => setNotice(null)}
        >
          Dismiss
        </Button>
      </div>
    </Alert>
  ) : null;

  // On the page before it has words: a live region added with its words
  // already in it is not read out.
  const region = (
    <div
      aria-live="polite"
      data-testid="explorer-move-notice"
      className={notice ? "shrink-0 border-t border-border/60 p-2" : "shrink-0"}
    >
      {shown}
    </div>
  );

  return { request, dialog, notice: region };
}
