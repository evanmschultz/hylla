/**
 * The one way a dragged file or folder is moved. A folder asks first, naming
 * where it is and where it would go, because a folder holds work the person
 * cannot see from its name. Every move then offers Undo, and a move that did
 * not happen says why. Paths are named from the project's folder, short
 * enough to read at a glance, and in full on request.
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
import { ClippedText } from "@/components/ui/clipped-text";
import {
  Fragment,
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

/**
 * `path` from the project's folder down, named by that folder: the part a
 * reader needs to tell two places in one project apart. A path outside the
 * project, or a project at the disk's root, is given whole.
 */
export function inProject(path: string, root: string | null): string {
  if (!root || root === "/") return path;
  const base = root.endsWith("/") ? root.slice(0, -1) : root;
  if (path !== base && !path.startsWith(`${base}/`)) return path;
  return `${nameOf(base)}${path.slice(base.length)}`;
}

/**
 * A path that wraps only after a "/", so every folder name is read whole: a
 * name broken across two lines reads as two names. A name wider than the box
 * ends in an ellipsis, so the cut is seen, and shows whole on hover or focus.
 */
export function PathText({ path }: { path: string }): ReactElement {
  const parts = path.split("/");
  return (
    <span>
      {parts.map((part, i) => (
        // A path's parts never reorder, so the place is the key.
        // biome-ignore lint/suspicious/noArrayIndexKey: see above
        <Fragment key={i}>
          {i > 0 ? (
            <>
              /<wbr />
            </>
          ) : null}
          <ClippedText text={part} inline />
        </Fragment>
      ))}
    </span>
  );
}

/** Two paths, each on its own line, broken only between folder names. */
function FromTo({ from, to }: { from: string; to: string }): ReactElement {
  return (
    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-2 gap-y-1 text-left">
      <dt className="text-foreground">From</dt>
      <dd className="min-w-0" data-testid="explorer-move-from">
        <PathText path={from} />
      </dd>
      <dt className="text-foreground">To</dt>
      <dd className="min-w-0" data-testid="explorer-move-to">
        <PathText path={to} />
      </dd>
    </dl>
  );
}

export function useConfirmedMove({
  move,
  isDir,
  touch,
  root,
}: {
  move: Move;
  /** Whether a path on screen is a folder; a folder asks first. */
  isDir: (path: string) => boolean | undefined;
  /** A finger's buttons are a finger's size. */
  touch: boolean;
  /** The project's folder: paths are named from it until asked in full. */
  root: string | null;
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
  // Short first; the whole path on request, kept for the next move too.
  const [whole, setWhole] = useState(false);
  const said = (path: string) => (whole ? path : inProject(path, root));
  const wholeMatters = (...paths: string[]) =>
    paths.some((p) => inProject(p, root) !== p);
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
  const small = touch ? "touch" : "sm";
  /** "Show full paths", only where a path was shortened. */
  const wholeToggle = (...paths: string[]) =>
    wholeMatters(...paths) ? (
      <Button
        type="button"
        variant="link"
        size={small}
        className="justify-start self-start px-0"
        onClick={() => setWhole((w) => !w)}
      >
        {whole ? "Show short paths" : "Show full paths"}
      </Button>
    ) : null;
  const target = asking ? joinPath(asking.toDir, nameOf(asking.from)) : "";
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
                <FromTo from={said(asking.from)} to={said(target)} />
              ) : null}
            </div>
          </AlertDialogDescription>
          {asking ? wholeToggle(asking.from, target) : null}
        </AlertDialogHeader>
        <AlertDialogFooter>
          {/* An alert dialog opens with focus here, so Enter keeps the
              folder where it is. */}
          <AlertDialogCancel size={size} data-move-action="cancel">
            Cancel
          </AlertDialogCancel>
          <AlertDialogAction
            size={size}
            data-move-action="move"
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

  const shown = notice ? (
    <Alert
      variant={notice.kind === "failed" ? "destructive" : "default"}
      data-tone={notice.kind === "failed" ? "error" : undefined}
      // A failure is said at once; a done move waits its turn in the
      // polite region around it.
      role={notice.kind === "failed" ? "alert" : undefined}
      // The paths scroll; the title and the buttons never leave view, so
      // Undo is always within reach, however long the paths.
      className="flex max-h-full min-h-0 w-auto flex-col"
    >
      <AlertTitle className="shrink-0">
        {notice.kind === "failed"
          ? notice.title
          : `Moved ${notice.name}${notice.back ? " back" : ""}`}
      </AlertTitle>
      <AlertDescription
        className="min-h-0 overflow-y-auto rounded-sm focus-visible:outline-2 focus-visible:outline-ring"
        data-testid="explorer-move-detail"
        // A key reaches what scrolls here, as a pointer does: WebKit gives
        // a scrolled box no stop of its own.
        tabIndex={0}
        role="group"
        aria-label={notice.kind === "failed" ? "Why" : "From and to"}
      >
        {notice.kind === "failed" ? (
          notice.reason
        ) : (
          <FromTo from={said(notice.from)} to={said(notice.to)} />
        )}
      </AlertDescription>
      <div className="mt-2 flex shrink-0 flex-wrap items-center gap-2">
        {notice.kind === "moved" && !notice.back ? (
          <Button
            type="button"
            variant="outline"
            size={small}
            data-move-action="undo"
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
        {notice.kind === "moved" ? wholeToggle(notice.from, notice.to) : null}
      </div>
    </Alert>
  ) : null;

  // On the page before it has words: a live region added with its words
  // already in it is not read out. Never more than half the explorer: long
  // paths in a narrow sidebar scroll inside it, and the tree keeps its room.
  const region = (
    <div
      aria-live="polite"
      data-testid="explorer-move-notice"
      className={
        notice
          ? "flex max-h-1/2 min-h-0 shrink-0 flex-col border-t border-border/60 p-2"
          : "shrink-0"
      }
    >
      {shown}
    </div>
  );

  return { request, dialog, notice: region };
}
