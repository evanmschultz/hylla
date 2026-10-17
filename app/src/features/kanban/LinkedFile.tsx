/**
 * A linked file's pinned lines: the Space preview and the full view (DL-644
 * item 6).
 *
 * Both read the file BY ITS PIN, the commit or the bytes the link was made
 * at, never today's file on disk, so a link never drifts to other lines. The
 * person's trust comes first (DL-420): until they say yes, the desktop reads
 * nothing and no code is drawn here, however the view was opened.
 *
 * The preview is a dialog over the card. Focus lands on its code, never on a
 * button: a button presses on Space's keyup, and the keyup of the Space that
 * opened the preview lands on whatever holds focus. Space or Esc closes it,
 * Return opens the full view. On the phone a tap opens the full view
 * straight away, full screen, with long lines wrapped.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { More } from "@/components/ui/fold-more";
import {
  FileNotOpened,
  FileTrustPrompt,
} from "@/features/trust/FileTrustPrompt";
import type {
  AttachmentTrust,
  HyllaClient,
  KanbanAttachment,
  KanbanLinkChanged,
  KanbanLinkRead,
  KanbanRevisionReason,
} from "@/lib/hylla";
import { cn } from "@/lib/utils";
import { forgetHovered, type PreviewHow } from "@/modules/markdown/linkSpace";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  type KeyboardEvent,
  type ReactElement,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  AttachmentContext,
  formatSize,
  type Refusal,
  Refused,
  refusalOf,
  viewerKind,
} from "./Attachments";
import { PinnedEditor } from "./PinnedEditor";

/** Which lines a link names: absent for the whole file. */
export type LinkedLines = { start: number; end: number } | undefined;

/** One open of a linked file, and where it was asked from. */
export interface LinkedFileOpening {
  attachment: KanbanAttachment;
  lines: LinkedLines;
  /** The link pressed or previewed: focus goes back there. */
  from: HTMLElement;
  /**
   * `focus`: Space on the focused link. `hover`: Space over the link with
   * nothing focused, so focus goes back to nothing. `press`: a click, a tap
   * or Return.
   */
  how: PreviewHow | "press";
}

type Pinned = Extract<KanbanLinkRead, { outcome: "pinned" }>;
type Unavailable = Extract<KanbanLinkRead, { outcome: "revision_unavailable" }>;

/** Where one read of a linked file stands. */
type Shown =
  | { kind: "reading" }
  | { kind: "ask"; trust: AttachmentTrust }
  | { kind: "denied"; trust: AttachmentTrust }
  | { kind: "pinned"; read: Pinned; text: string }
  | { kind: "not-text"; read: Pinned }
  | { kind: "unavailable"; read: Unavailable }
  | { kind: "content-changed" }
  | { kind: "content-gone"; reason: string }
  | { kind: "refused"; refusal: Refusal };

/** Bytes a person can read as text: no NUL in the first part of the file. */
function asText(bytes: ArrayBuffer): string | null {
  const head = new Uint8Array(bytes, 0, Math.min(bytes.byteLength, 8192));
  if (head.includes(0)) return null;
  return new TextDecoder("utf-8").decode(bytes);
}

/**
 * Reads the linked file by its pin, asking the person's trust first, and
 * records their answer when they give one.
 */
function useLinkedRead(client: HyllaClient, attachment: KanbanAttachment) {
  const host = useContext(AttachmentContext);
  const [shown, setShown] = useState<Shown>({ kind: "reading" });
  const [round, setRound] = useState(0);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // Set and read in the same tick: a double press lands before React shows
  // the buttons as waiting, and one answer must be saved once.
  const saving = useRef(false);
  const id = attachment.attachment_id;

  // `round` reads again once the person trusts the file.
  useEffect(() => {
    void round;
    let live = true;
    setShown({ kind: "reading" });
    (async (): Promise<Shown> => {
      const read = await client.linkRead(id);
      switch (read.outcome) {
        case "trust_required":
          return read.trust.state === "denied"
            ? { kind: "denied", trust: read.trust }
            : { kind: "ask", trust: read.trust };
        case "pinned": {
          const text = asText(
            await client.attachmentRead(id, read.attachment.size),
          );
          return text === null
            ? { kind: "not-text", read }
            : { kind: "pinned", read, text };
        }
        case "revision_unavailable":
          return { kind: "unavailable", read };
        case "content_changed":
          return { kind: "content-changed" };
        case "content_gone":
          return { kind: "content-gone", reason: read.reason };
      }
    })().then(
      (next) => live && setShown(next),
      (e: unknown) =>
        live && setShown({ kind: "refused", refusal: refusalOf(e) }),
    );
    return () => {
      live = false;
    };
  }, [client, id, round]);

  const answer = async (decision: "trusted" | "denied"): Promise<void> => {
    if (saving.current) return;
    saving.current = true;
    setBusy(true);
    setProblem(null);
    try {
      const trust = await client.attachmentTrustSet(id, decision);
      host?.answered();
      if (decision === "trusted") setRound((r) => r + 1);
      else setShown({ kind: "denied", trust });
    } catch (e) {
      setProblem(e instanceof Error ? e.message : String(e));
    } finally {
      saving.current = false;
      setBusy(false);
    }
  };
  const reconsider = (trust: AttachmentTrust) =>
    setShown({ kind: "ask", trust });
  return { shown, answer, reconsider, busy, problem };
}

/** "attachment.rs L540–585" said in words: lines 540 to 585. */
function linesWords(lines: LinkedLines): string {
  if (lines === undefined) return "";
  return lines.start === lines.end
    ? ` line ${lines.start}`
    : ` lines ${lines.start} to ${lines.end}`;
}

/** The pin in words: the commit and branch, or the bytes. */
function pinWords(read: Pinned): string {
  return read.commit === undefined
    ? "Pinned to these bytes: not in a commit."
    : `As of commit ${read.commit.slice(0, 7)} on ${read.branch ?? "its branch"}.`;
}

/** What the person is told about today's file, beside the pinned one. */
function changedWords(
  changed: KanbanLinkChanged,
  branch: string | undefined,
): { words: string; warn: boolean } | null {
  const on = branch ?? "its branch";
  switch (changed.state) {
    case "edited":
      return {
        words: `Changed since this link. Today's version on ${on} differs.`,
        warn: true,
      };
    case "gone":
      return {
        words: `Moved or deleted on ${on} since this link.`,
        warn: true,
      };
    case "unknown":
      return {
        words:
          changed.reason === "branch_gone"
            ? `Can't check for changes: branch ${on} is gone.`
            : "Can't check for changes: the repository can't be read.",
        warn: false,
      };
    default:
      return null;
  }
}

const REVISION_WORDS: Record<KanbanRevisionReason, (commit: string) => string> =
  {
    not_in_repo: (c) => `Commit ${c} is no longer in the repository.`,
    repo_missing: () => "The repository's folder is gone.",
    not_a_git_repo: () => "That folder holds no Git repository now.",
    shallow: (c) => `This clone may stop before commit ${c}.`,
    lfs_pointer: () => "Stored with Git LFS: Hylla can't pin its lines.",
    unreadable: () => "The repository can't be read.",
  };

/** A state with no code to draw: said plainly, the system's words behind More. */
function NoCode({ shown }: { shown: Shown }): ReactElement | null {
  switch (shown.kind) {
    case "unavailable":
      return (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Can't show the linked version</AlertTitle>
          <AlertDescription>
            <div>
              {REVISION_WORDS[shown.read.reason](shown.read.commit.slice(0, 7))}
            </div>
            <More title="More" testId="link-unavailable-more">
              {shown.read.detail}
            </More>
          </AlertDescription>
        </Alert>
      );
    case "content-changed":
      return (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Can't show the linked lines</AlertTitle>
          <AlertDescription>
            The file changed since this link. Hylla will not show other lines in
            its place.
          </AlertDescription>
        </Alert>
      );
    case "content-gone":
      return (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>The file is gone</AlertTitle>
          <AlertDescription>
            <More title="More" testId="link-gone-more">
              {shown.reason}
            </More>
          </AlertDescription>
        </Alert>
      );
    case "not-text":
      return (
        <p role="status">
          Hylla shows the lines of a text file here. Open this file from the
          card's files.
        </p>
      );
    case "refused":
      return <Refused refusal={shown.refusal} />;
    case "reading":
      return (
        <p role="status" className="text-muted-foreground">
          Reading the linked version…
        </p>
      );
    default:
      return null;
  }
}

/** What is said about today's file, under the pinned lines. */
function ChangedNote({
  read,
  onOpenCurrent,
}: {
  read: Pinned;
  onOpenCurrent?: () => void;
}): ReactElement | null {
  const said = changedWords(read.changed, read.branch);
  if (said === null) return null;
  return (
    <div
      role="status"
      data-testid="link-changed"
      className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-md border border-ring bg-accent px-3 py-2 text-accent-foreground"
    >
      <span className="min-w-0 flex-1">{said.words}</span>
      {said.warn && onOpenCurrent !== undefined && (
        <Button
          type="button"
          variant="outline"
          size={isPhoneBuild() ? "touch" : "sm"}
          onClick={onOpenCurrent}
        >
          Open current
        </Button>
      )}
    </div>
  );
}

/** The first and last line the preview draws around the range. */
const PREVIEW_AROUND = 200;

/** The pinned text as numbered lines, the linked range marked. */
function PreviewCode({
  text,
  lines,
  label,
  regionRef,
  onReturn,
}: {
  text: string;
  lines: LinkedLines;
  label: string;
  regionRef: { current: HTMLElement | null };
  onReturn: () => void;
}): ReactElement {
  const all = text.split(/\r?\n/);
  // A very long file is drawn around its range, and says so.
  const first = Math.max(1, (lines?.start ?? 1) - PREVIEW_AROUND);
  const last = Math.min(all.length, (lines?.end ?? 1) + PREVIEW_AROUND);
  const drawn = all.slice(first - 1, last);
  const cut = first > 1 || last < all.length;
  useLayoutEffect(() => {
    const region = regionRef.current;
    if (region === null || lines === undefined) return;
    const row = region.querySelector<HTMLElement>(
      `[data-line="${lines.start}"]`,
    );
    // The line before the range shows too, so the range reads in context.
    // That line's own top is the scroll stop: a fixed offset lands inside a
    // row and leaves half of it cut at the edge.
    if (row === null) return;
    const before = row.previousElementSibling;
    region.scrollTop = before instanceof HTMLElement ? before.offsetTop : 0;
  }, [regionRef, lines]);
  const width = String(last).length;
  return (
    <>
      <section
        ref={regionRef}
        aria-label={label}
        // In the Tab cycle, first: the code is what the preview is for, and
        // a region that scrolls must take the keyboard to scroll.
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll
        tabIndex={0}
        data-linked-code=""
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.preventDefault();
            onReturn();
          }
        }}
        // No `outline-none` here: in Tailwind 4 it pins the outline's style
        // to `none`, and the ring would never draw.
        className="relative min-h-0 flex-1 overflow-auto rounded-md border bg-card py-2 font-mono text-body focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
      >
        <pre className="min-w-max">
          {drawn.map((line, i) => {
            const n = first + i;
            const linked =
              lines !== undefined && n >= lines.start && n <= lines.end;
            return (
              <div
                key={n}
                data-line={n}
                data-linked-line={linked ? "" : undefined}
                className={cn(
                  "flex border-l-2 border-transparent pr-3",
                  linked && "border-primary bg-accent text-accent-foreground",
                )}
              >
                <span
                  aria-hidden="true"
                  className={cn(
                    "shrink-0 select-none px-3 text-right text-muted-foreground",
                    linked && "font-bold text-foreground",
                  )}
                  style={{ minWidth: `${width + 2}ch` }}
                >
                  {n}
                </span>
                <span>{line}</span>
              </div>
            );
          })}
        </pre>
      </section>
      {cut && (
        <p className="text-small text-muted-foreground">
          {`Showing lines ${first} to ${last} of ${all.length}. Open full size for all of it.`}
        </p>
      )}
    </>
  );
}

/** A window below the layout's first breakpoint. */
const NARROW = "(width < 40rem)";

/**
 * The phone build, or a window below the layout's first breakpoint, kept
 * true as the window is resized: a view opened wide and then narrowed must
 * not keep a layout that no longer fits.
 */
function useNarrowScreen(): boolean {
  const [narrow, setNarrow] = useState(
    () =>
      isPhoneBuild() ||
      (typeof window.matchMedia === "function" &&
        window.matchMedia(NARROW).matches),
  );
  useEffect(() => {
    if (isPhoneBuild() || typeof window.matchMedia !== "function") return;
    const query = window.matchMedia(NARROW);
    const follow = (): void => setNarrow(query.matches);
    follow();
    query.addEventListener("change", follow);
    return () => query.removeEventListener("change", follow);
  }, []);
  return narrow;
}

/** Where focus goes when a view of a linked file closes. */
function returnFocus(opening: LinkedFileOpening): void {
  // Opened over a hovered link with nothing focused: focus stays on nothing.
  if (opening.how === "hover") return;
  if (opening.from.isConnected) opening.from.focus();
}

/** Space or Return the dialog takes, and what each does. */
function isControl(target: EventTarget): boolean {
  return (
    target instanceof Element &&
    target.closest(
      'button, [role="button"], a[href], input, textarea, select, [contenteditable="true"]',
    ) !== null
  );
}

/**
 * The Space preview of a linked file: its pinned lines, scrolled to the range
 * and marked, over the card.
 */
export function LinkPreview({
  client,
  opening,
  onClose,
  onFull,
  onOpenCurrent,
}: {
  client: HyllaClient;
  opening: LinkedFileOpening;
  onClose: () => void;
  onFull: () => void;
  onOpenCurrent?: () => void;
}): ReactElement {
  const { attachment, lines } = opening;
  const { shown, answer, reconsider, busy, problem } = useLinkedRead(
    client,
    attachment,
  );
  const content = useRef<HTMLDivElement | null>(null);
  const region = useRef<HTMLElement | null>(null);
  // The Space that opened the preview is still down: its keyup presses
  // nothing here, whatever holds focus when it lands.
  const armed = useRef(opening.how !== "press");
  const label = `${lines === undefined ? "All" : `Lines ${lines.start} to ${lines.end}`} of ${attachment.file_name}${lines === undefined ? "" : ", highlighted"}`;
  // The code arrives after the dialog opens: focus moves to it then, unless
  // the person has already moved it somewhere of their own.
  useEffect(() => {
    if (shown.kind !== "pinned") return;
    if (document.activeElement === content.current) region.current?.focus();
  }, [shown.kind]);
  const close = (): void => {
    forgetHovered();
    onClose();
  };
  const keys = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key !== " " || e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.nativeEvent.isComposing) return;
    // Held: nothing, so a held Space never flickers the preview or scrolls.
    if (e.repeat) {
      e.preventDefault();
      return;
    }
    armed.current = false;
    // A control keeps its own Space: Close closes, Open full size opens.
    if (isControl(e.target)) return;
    e.preventDefault();
    close();
  };
  const keyUp = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key !== " " || !armed.current) return;
    armed.current = false;
    e.preventDefault();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && close()}>
      <DialogContent
        ref={content}
        tabIndex={-1}
        data-testid="link-preview"
        data-attachment-id={attachment.attachment_id}
        data-step={shown.kind}
        showCloseButton={shown.kind === "ask"}
        className="flex max-h-[round(down,88vh,1px)] flex-col gap-4 overflow-hidden sm:max-w-3xl"
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          (region.current ?? content.current)?.focus();
        }}
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          returnFocus(opening);
        }}
        onKeyDown={keys}
        onKeyUp={keyUp}
      >
        {shown.kind === "ask" ? (
          <FileTrustPrompt
            trust={shown.trust}
            kind={viewerKind(attachment.media_type)}
            sizeLabel={formatSize(shown.trust.size)}
            busy={busy}
            problem={problem}
            onTrust={() => void answer("trusted")}
            onDeny={() => void answer("denied")}
          />
        ) : (
          <>
            <DialogHeader className="shrink-0">
              <DialogTitle className="break-all">
                {attachment.file_name}
                <span className="sr-only">{linesWords(lines)}</span>
                {lines !== undefined && (
                  <span
                    aria-hidden="true"
                    className="ml-2 whitespace-nowrap font-bold font-mono"
                  >
                    L{lines.start}–{lines.end}
                  </span>
                )}
              </DialogTitle>
              <DialogDescription>
                {shown.kind === "pinned" || shown.kind === "not-text"
                  ? pinWords(shown.read)
                  : "The linked version of this file."}
              </DialogDescription>
            </DialogHeader>
            {shown.kind === "denied" ? (
              <FileNotOpened
                trust={shown.trust}
                onReconsider={() => reconsider(shown.trust)}
              />
            ) : shown.kind === "pinned" ? (
              <>
                <PreviewCode
                  text={shown.text}
                  lines={lines}
                  label={label}
                  regionRef={region}
                  onReturn={onFull}
                />
                <ChangedNote read={shown.read} onOpenCurrent={onOpenCurrent} />
              </>
            ) : (
              <NoCode shown={shown} />
            )}
            <p className="shrink-0 text-small text-muted-foreground">
              Space or Esc closes. Return opens full size. Tab moves to the
              buttons.
            </p>
            <DialogFooter className="shrink-0">
              <DialogClose asChild>
                <Button type="button" variant="outline">
                  Close
                </Button>
              </DialogClose>
              <Button type="button" onClick={onFull}>
                Open full size
              </Button>
            </DialogFooter>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}

/**
 * The full view of a linked file: its pinned bytes, read-only, the range
 * marked and scrolled to. Full screen on the phone, with long lines wrapped
 * so a continuation always starts right of its own line's first character.
 */
export function LinkFullView({
  client,
  opening,
  onClose,
  onOpenCurrent,
}: {
  client: HyllaClient;
  opening: LinkedFileOpening;
  onClose: () => void;
  onOpenCurrent?: () => void;
}): ReactElement {
  const { attachment, lines } = opening;
  // A phone, or a window as narrow as one: the view takes the whole screen,
  // and long lines wrap, so the linked lines read without scrolling sideways.
  const phone = useNarrowScreen();
  const [wrap, setWrap] = useState(phone);
  // A change of layout brings its own wrapping: wrapped where the screen is
  // narrow, one row per line where it is wide.
  useEffect(() => setWrap(phone), [phone]);
  const { shown, answer, reconsider, busy, problem } = useLinkedRead(
    client,
    attachment,
  );
  const content = useRef<HTMLDivElement | null>(null);
  const close = (): void => {
    forgetHovered();
    onClose();
  };
  const size = phone ? "touch" : "sm";
  return (
    <Dialog open onOpenChange={(open) => !open && close()}>
      <DialogContent
        ref={content}
        tabIndex={-1}
        data-testid="link-full-view"
        data-attachment-id={attachment.attachment_id}
        data-step={shown.kind}
        data-full-screen={phone ? "" : undefined}
        showCloseButton={false}
        className={cn(
          "flex flex-col gap-3 overflow-hidden",
          phone
            ? "top-0 left-0 h-dvh w-screen max-w-none translate-x-0 translate-y-0 rounded-none p-3 pt-[max(var(--safe-top),0.75rem)] pb-[max(var(--safe-bottom),0.75rem)] sm:max-w-none"
            : "h-[round(down,88vh,1px)] w-[calc(100%-2rem)] sm:max-w-5xl",
        )}
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          content.current?.focus();
        }}
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          returnFocus(opening);
        }}
      >
        {shown.kind === "ask" ? (
          <FileTrustPrompt
            trust={shown.trust}
            kind={viewerKind(attachment.media_type)}
            sizeLabel={formatSize(shown.trust.size)}
            busy={busy}
            problem={problem}
            onTrust={() => void answer("trusted")}
            onDeny={() => void answer("denied")}
          />
        ) : (
          <>
            <div className="flex shrink-0 flex-wrap items-start gap-2">
              {phone && (
                <DialogClose asChild>
                  <Button type="button" variant="outline" size="touch">
                    Back
                  </Button>
                </DialogClose>
              )}
              <DialogHeader className="min-w-0 flex-1">
                <DialogTitle className="break-all">
                  {attachment.file_name}
                  <span className="sr-only">{linesWords(lines)}</span>
                  {lines !== undefined && (
                    <span
                      aria-hidden="true"
                      className="ml-2 whitespace-nowrap font-bold font-mono"
                    >
                      L{lines.start}–{lines.end}
                    </span>
                  )}
                </DialogTitle>
                <DialogDescription>
                  {shown.kind === "pinned" || shown.kind === "not-text"
                    ? pinWords(shown.read)
                    : "The linked version of this file."}
                </DialogDescription>
              </DialogHeader>
              {shown.kind === "pinned" && (
                <Button
                  type="button"
                  variant="outline"
                  size={size}
                  onClick={() => setWrap((w) => !w)}
                >
                  {wrap ? "Don't wrap" : "Wrap lines"}
                </Button>
              )}
              {!phone && (
                <DialogClose asChild>
                  <Button type="button" variant="outline" size={size}>
                    Close
                  </Button>
                </DialogClose>
              )}
            </div>
            {shown.kind === "denied" ? (
              <FileNotOpened
                trust={shown.trust}
                onReconsider={() => reconsider(shown.trust)}
              />
            ) : shown.kind === "pinned" ? (
              <>
                <PinnedEditor
                  text={shown.text}
                  fileName={attachment.file_name}
                  lines={lines}
                  wrap={wrap}
                  label={`${attachment.file_name}, ${pinWords(shown.read)}${linesWords(lines) === "" ? "" : `${linesWords(lines)} highlighted.`} Read only.`}
                  focusOnOpen={!phone}
                />
                <ChangedNote read={shown.read} onOpenCurrent={onOpenCurrent} />
              </>
            ) : (
              <NoCode shown={shown} />
            )}
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
