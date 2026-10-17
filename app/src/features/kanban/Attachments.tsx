/**
 * Files a card points at, and how one is opened.
 *
 * An attachment is a REFERENCE to a file on the desktop. A thumbnail's bytes
 * arrive by attachment id only, over the same client on desktop and phone,
 * and live in memory as blobs until the card closes; nothing is written.
 *
 * Opening a file opens it where every file in the app opens (DL-456): the
 * app's own file viewer and editor, never a viewer of the card's own. The
 * desktop holds a linked file back until the person has said they trust it,
 * so the open first reads the file's facts and, unless the answer is yes,
 * asks. A thumbnail of a file not yet trusted stays empty.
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
import { folderLabel } from "@/features/attachments/AddFiles";
import {
  FileNotOpened,
  FileTrustPrompt,
  type FileViewerKind,
} from "@/features/trust/FileTrustPrompt";
import {
  type AttachmentTrust,
  attachmentTrustOf,
  type HyllaClient,
  HyllaClientError,
  type KanbanAttachment,
} from "@/lib/hylla";
import { Link01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  createContext,
  type ReactElement,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { canMarkUp } from "./markup/phoneMarkup";

/** What kind of file a media type is, which decides thumbnail or chip. */
export type AttachmentView = "image" | "text" | "pdf" | "other";

export function attachmentView(mediaType: string): AttachmentView {
  const type = mediaType.toLowerCase();
  if (type.startsWith("image/")) return "image";
  if (type.startsWith("text/") || type === "application/json") return "text";
  if (type === "application/pdf") return "pdf";
  return "other";
}

/**
 * Said once beside a card's files: the board holds a link to each, never the
 * file. True of a file linked where it lay and of one saved into the
 * project's attachments folder alike, which is where each says it is.
 */
export const LINK_NOTE =
  "Links to files on the desktop. The board keeps no copy.";

/** The mark on every file control: this is a link, not a copy. */
export function LinkMark({ size = 14 }: { size?: number }): ReactElement {
  return (
    <HugeiconsIcon
      icon={Link01Icon}
      size={size}
      strokeWidth={2}
      aria-hidden="true"
      data-testid="attachment-link-icon"
      className="shrink-0"
    />
  );
}

/** Said where the board runs on its own, with no file viewer to open in. */
const NO_VIEWER = "Open this card in the Hylla app to see its files.";

/** A size a reader takes in at a glance. */
export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * Why a file could not be opened. `message` is the short sentence; `detail`,
 * when the desktop sent one, is the full text with the file's path, shown
 * only behind "More".
 */
export interface Refusal {
  message: string;
  detail?: string;
  /** Set when the file was held back for want of the person's trust. */
  trust?: AttachmentTrust;
}

/** The file's facts, when `e` is the desktop holding it back until trusted. */
function trustAsked(e: unknown): AttachmentTrust | undefined {
  return e instanceof HyllaClientError
    ? attachmentTrustOf(e.body?.trust)
    : undefined;
}

export function refusalOf(e: unknown): Refusal {
  const detail =
    e instanceof HyllaClientError && typeof e.body?.detail === "string"
      ? e.body.detail
      : undefined;
  const message = e instanceof Error ? e.message : String(e);
  const trust = trustAsked(e);
  return {
    message,
    ...(detail === undefined ? {} : { detail }),
    ...(trust === undefined ? {} : { trust }),
  };
}

/**
 * Attachment reads while a card is open. A thumbnail reads its file once per
 * card open; the facts are read afresh on every open, so an answer given
 * elsewhere since is the one acted on.
 */
export interface AttachmentStore {
  /** A thumbnail's image, read once per card open. */
  url(a: KanbanAttachment): Promise<string>;
  /** The file's facts and the person's answer about it, read now. */
  facts(a: KanbanAttachment): Promise<AttachmentTrust>;
  /** Saves the person's answer to "trust this file?". */
  decide(
    a: KanbanAttachment,
    decision: "trusted" | "denied",
  ): Promise<AttachmentTrust>;
  /** Releases every blob URL; the store answers nothing after. */
  dispose(): void;
}

export function createAttachmentStore(client: HyllaClient): AttachmentStore {
  const thumbnails = new Map<string, Promise<string>>();
  const minted: string[] = [];
  let disposed = false;
  const read = async (a: KanbanAttachment): Promise<Blob> =>
    new Blob([await client.attachmentRead(a.attachment_id, a.size)], {
      type: a.media_type,
    });
  const mint = (b: Blob): string => {
    if (disposed) throw new Error("The card was closed.");
    const url = URL.createObjectURL(b);
    minted.push(url);
    return url;
  };
  return {
    url(a) {
      let held = thumbnails.get(a.attachment_id);
      if (held === undefined) {
        held = read(a).then(mint);
        // A refusal is not kept: the file may be restored and read again.
        held.catch(() => thumbnails.delete(a.attachment_id));
        thumbnails.set(a.attachment_id, held);
      }
      return held;
    },
    facts(a) {
      return client.attachmentTrust(a.attachment_id);
    },
    decide(a, decision) {
      return client.attachmentTrustSet(a.attachment_id, decision);
    },
    dispose() {
      disposed = true;
      for (const url of minted) URL.revokeObjectURL(url);
      minted.length = 0;
      thumbnails.clear();
    },
  };
}

export interface AttachmentHost {
  store: AttachmentStore | null;
  /** `opener` is the control that asked, so a question it raises returns there. */
  open: (a: KanbanAttachment, opener: HTMLElement) => void;
  /** Goes up each time the person answers "trust this file?". */
  answers: number;
  /** Called once an answer is saved, so a thumbnail held back reads again. */
  answered: () => void;
  /**
   * The project being worked in, so where a file was saved is said from its
   * name; `null` while it is not known.
   */
  project?: string | null;
  /**
   * Marks up a copy of a file in another app, where the device has no markup
   * tools in Hylla itself (DL-585 item 3); absent where a file is marked up
   * as it opens, or not at all.
   */
  markUp?: (a: KanbanAttachment) => void;
}

/** "Mark up" under a file the host can mark up a copy of. */
function MarkUpButton({ a }: { a: KanbanAttachment }): ReactElement | null {
  const markUp = useContext(AttachmentContext)?.markUp;
  if (markUp === undefined || !canMarkUp(a.media_type)) return null;
  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className="self-start"
      aria-label={`Mark up ${a.file_name}`}
      onClick={() => markUp(a)}
    >
      Mark up
    </Button>
  );
}

/** The file being opened and the control that asked for it. */
export interface Opening {
  attachment: KanbanAttachment;
  opener: HTMLElement;
}

/** Provided by the card panel, so any entry in the thread can list its files. */
export const AttachmentContext = createContext<AttachmentHost | null>(null);

type Loaded<T> =
  | { kind: "loading" }
  | { kind: "ready"; value: T }
  | { kind: "failed"; refusal: Refusal };

function useLoaded<T>(
  load: ((store: AttachmentStore) => Promise<T>) | null,
  store: AttachmentStore | null,
  key: string,
): Loaded<T> {
  const [state, setState] = useState<{ key: string; loaded: Loaded<T> }>({
    key,
    loaded: { kind: "loading" },
  });
  // `load` is rebuilt every render; `key` names what it acts on.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` stands for `load`
  useEffect(() => {
    if (store === null || load === null) return;
    let live = true;
    load(store).then(
      (value) => live && setState({ key, loaded: { kind: "ready", value } }),
      (e: unknown) =>
        live &&
        setState({ key, loaded: { kind: "failed", refusal: refusalOf(e) } }),
    );
    return () => {
      live = false;
    };
  }, [store, key]);
  return state.key === key ? state.loaded : { kind: "loading" };
}

function Thumbnail({ a }: { a: KanbanAttachment }): ReactElement {
  const host = useContext(AttachmentContext);
  const src = useLoaded(
    (s) => s.url(a),
    host?.store ?? null,
    `${a.attachment_id}:${host?.answers ?? 0}`,
  );
  return (
    <button
      type="button"
      data-attachment-id={a.attachment_id}
      aria-label={`Open linked file ${a.file_name}`}
      onClick={(e) => host?.open(a, e.currentTarget)}
      className="flex w-28 flex-col gap-1 rounded-md border p-1 text-left hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring"
    >
      <span className="flex h-20 w-full items-center justify-center overflow-hidden rounded-sm bg-muted">
        {src.kind === "ready" ? (
          <img src={src.value} alt="" className="h-full w-full object-cover" />
        ) : (
          <span className="px-1 text-center text-small text-muted-foreground">
            {src.kind === "loading"
              ? "Loading…"
              : src.refusal.trust === undefined
                ? "Can't show"
                : "Not opened yet"}
          </span>
        )}
      </span>
      <span className="flex min-w-0 items-center gap-1 text-label">
        <LinkMark size={12} />
        <span className="truncate underline underline-offset-2">
          {a.file_name}
        </span>
      </span>
    </button>
  );
}

function Chip({ a }: { a: KanbanAttachment }): ReactElement {
  const host = useContext(AttachmentContext);
  return (
    <button
      type="button"
      data-attachment-id={a.attachment_id}
      aria-label={`Open linked file ${a.file_name}, ${formatSize(a.size)}`}
      onClick={(e) => host?.open(a, e.currentTarget)}
      className="flex min-h-11 max-w-full items-center gap-2 rounded-md border px-2 py-1 text-left text-label hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring"
    >
      <LinkMark size={16} />
      <span className="truncate underline underline-offset-2">
        {a.file_name}
      </span>
    </button>
  );
}

/** What kind of file a media type is, in a word or two. */
export function typeLabel(mediaType: string): string {
  const type = mediaType.toLowerCase();
  const named: Record<string, string> = {
    "application/pdf": "PDF",
    "application/json": "JSON",
    "text/markdown": "Markdown",
    "text/plain": "Text",
    "image/jpeg": "JPEG image",
    "image/svg+xml": "SVG image",
  };
  const known = named[type];
  if (known !== undefined) return known;
  if (type.startsWith("image/")) {
    return `${type.slice("image/".length).toUpperCase()} image`;
  }
  return mediaType;
}

/** Said where a file was attached before the time was kept. */
export const TIME_NOT_RECORDED = "time not recorded";

/** When a file was added, in the reader's own clock and words. */
export function addedLabel(at: string | null | undefined): string {
  if (at === undefined || at === null) return TIME_NOT_RECORDED;
  const when = new Date(at);
  // A time the desktop sent that no clock reads is shown as sent, not hidden.
  if (Number.isNaN(when.getTime())) return at;
  return new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(when);
}

/**
 * What a file is, one fact a line: its type and size, who added it and when,
 * and where it was saved, said from the project's name when inside it.
 */
function FileFacts({ a }: { a: KanbanAttachment }): ReactElement {
  const project = useContext(AttachmentContext)?.project ?? null;
  return (
    <div
      data-testid="attachment-facts"
      className="flex min-w-0 flex-col text-small text-muted-foreground [overflow-wrap:anywhere]"
    >
      <span>
        {typeLabel(a.media_type)} · {formatSize(a.size)}
      </span>
      {a.copy_of != null && (
        <span data-testid="attachment-copy-of" className="text-foreground">
          Marked copy of {a.copy_of.file_name}
        </span>
      )}
      <span>
        Added by {a.author} · {addedLabel(a.added_at)}
      </span>
      {a.folder !== undefined && a.folder !== "" && (
        <span>Saved in {folderLabel(a.folder, project)}</span>
      )}
    </div>
  );
}

/**
 * One node's files, image thumbnails first, then the rest; each with what it
 * is, who added it, when, and where it was saved.
 */
export function AttachmentList({
  attachments,
}: {
  attachments: KanbanAttachment[] | undefined;
}): ReactElement | null {
  if (attachments === undefined || attachments.length === 0) return null;
  const images = attachments.filter(
    (a) => attachmentView(a.media_type) === "image",
  );
  const others = attachments.filter(
    (a) => attachmentView(a.media_type) !== "image",
  );
  return (
    <ul aria-label="Attached files" className="flex flex-col gap-2">
      {images.map((a) => (
        <li
          key={a.attachment_id}
          data-file-id={a.attachment_id}
          className="flex min-w-0 items-start gap-2"
        >
          <Thumbnail a={a} />
          <div className="flex min-w-0 flex-col gap-1">
            <FileFacts a={a} />
            <MarkUpButton a={a} />
          </div>
        </li>
      ))}
      {others.map((a) => (
        <li
          key={a.attachment_id}
          data-file-id={a.attachment_id}
          className="flex min-w-0 flex-col gap-1"
        >
          <Chip a={a} />
          <FileFacts a={a} />
          <MarkUpButton a={a} />
        </li>
      ))}
    </ul>
  );
}

/**
 * The short reason, always; the full text, with the file's path, only when
 * the reader opens "More", with the card's one fold arrow.
 */
export function Refused({ refusal }: { refusal: Refusal }): ReactElement {
  return (
    <Alert variant="destructive" data-tone="error">
      <AlertTitle>Can't open this file</AlertTitle>
      <AlertDescription>
        <div>{refusal.message}</div>
        {refusal.detail !== undefined && (
          <More title="More" testId="attachment-refusal-more">
            {refusal.detail}
          </More>
        )}
      </AlertDescription>
    </Alert>
  );
}

/** What the question about a file says it opens as. */
export function viewerKind(mediaType: string): FileViewerKind {
  const view = attachmentView(mediaType);
  return view === "other" ? "file" : view;
}

/** Where one open of one file stands. */
type Step =
  | { kind: "checking" }
  | { kind: "ask"; trust: AttachmentTrust }
  | { kind: "denied"; trust: AttachmentTrust }
  | { kind: "refused"; refusal: Refusal }
  | { kind: "nowhere" }
  | { kind: "done" };

/**
 * Opens a file a card links where every file opens, asking first unless the
 * person already trusts it. A trusted file opens with nothing drawn: no
 * window comes up between the card and the file. The question, a refusal,
 * or "you chose not to open it" shows in a small window of its own, and
 * closing it returns to the control that asked.
 *
 * @param onOpenFile the app's own way to open a file by its path, told which
 *   attachment it is so its bytes can be read by id; absent where the board
 *   runs alone, which then says so
 * @param onMarkup opens a file the device's own viewer can mark up there, in
 *   place of `onOpenFile` (DL-577): given for the files `canMarkUp` takes
 * @param onDone the open is over: the file opened, or the person left it
 */
export function CardFileOpen({
  opening,
  onOpenFile,
  onMarkup,
  onDone,
}: {
  opening: Opening | null;
  onOpenFile?: (path: string, attachment: KanbanAttachment) => void;
  onMarkup?: MarkupOpener;
  onDone: () => void;
}): ReactElement | null {
  if (opening === null) return null;
  // Keyed by file, so each open is a new read and a new question.
  return (
    <OpenOneFile
      key={opening.attachment.attachment_id}
      opening={opening}
      onOpenFile={onOpenFile}
      onMarkup={onMarkup}
      onDone={onDone}
    />
  );
}

/** Opens a file in the device's own viewer with its markup tools. */
export interface MarkupOpener {
  /** Whether a file of this media type opens there. */
  takes: (mediaType: string) => boolean;
  open: (attachment: KanbanAttachment) => void;
}

function OpenOneFile({
  opening,
  onOpenFile,
  onMarkup,
  onDone,
}: {
  opening: Opening;
  onOpenFile?: (path: string, attachment: KanbanAttachment) => void;
  onMarkup?: MarkupOpener;
  onDone: () => void;
}): ReactElement | null {
  const { attachment, opener } = opening;
  const host = useContext(AttachmentContext);
  const store = host?.store ?? null;
  const [step, setStep] = useState<Step>({ kind: "checking" });
  const [busy, setBusy] = useState(false);
  // Set and read in the same tick: a double press lands before React shows
  // the buttons as waiting, and one answer must be saved once.
  const saving = useRef(false);
  const [problem, setProblem] = useState<string | null>(null);
  // The latest of each, so the read below runs once per open.
  const open = useRef(onOpenFile);
  open.current = onOpenFile;
  const markup = useRef(onMarkup);
  markup.current = onMarkup;
  const done = useRef(onDone);
  done.current = onDone;

  // Opens the file at `path` where every file opens; where the board runs
  // alone there is no such place, and that is said instead. A file the
  // device's own viewer marks up opens there instead (DL-577).
  const openAt = (path: string): void => {
    const marks = markup.current;
    if (marks?.takes(attachment.media_type)) {
      setStep({ kind: "done" });
      marks.open(attachment);
      done.current();
      return;
    }
    const opener = open.current;
    if (opener === undefined) {
      setStep({ kind: "nowhere" });
      return;
    }
    setStep({ kind: "done" });
    opener(path, attachment);
    done.current();
  };
  const openRef = useRef(openAt);
  openRef.current = openAt;

  useEffect(() => {
    if (store === null) return;
    let live = true;
    store.facts(attachment).then(
      (trust) => {
        if (!live) return;
        if (trust.state === "trusted") {
          openRef.current(trust.path);
          return;
        }
        setStep(
          trust.state === "denied"
            ? { kind: "denied", trust }
            : { kind: "ask", trust },
        );
      },
      (e: unknown) =>
        live && setStep({ kind: "refused", refusal: refusalOf(e) }),
    );
    return () => {
      live = false;
    };
  }, [store, attachment]);

  const answer = async (decision: "trusted" | "denied"): Promise<void> => {
    if (saving.current || store === null) return;
    saving.current = true;
    setBusy(true);
    setProblem(null);
    try {
      const trust = await store.decide(attachment, decision);
      host?.answered();
      if (decision === "trusted") {
        openAt(trust.path);
        return;
      }
      setStep({ kind: "done" });
      done.current();
    } catch (e) {
      setProblem(e instanceof Error ? e.message : String(e));
    } finally {
      saving.current = false;
      setBusy(false);
    }
  };

  if (step.kind === "checking" || step.kind === "done") return null;
  return (
    <Dialog open onOpenChange={(o) => !o && onDone()}>
      <DialogContent
        data-testid="card-file-open"
        data-attachment-id={attachment.attachment_id}
        data-step={step.kind}
        // The question is long on a phone: only its middle scrolls. Its
        // height is whole px: a fraction of one leaves the last line of the
        // part that scrolls a fraction of a pixel past its edge, however far
        // it is scrolled.
        className="flex max-h-[round(down,92vh,1px)] flex-col overflow-hidden max-sm:max-w-[calc(100%-1rem)] max-sm:px-3"
        // Every other step ends on a Close in words, so one close is drawn.
        showCloseButton={step.kind === "ask"}
        onCloseAutoFocus={(e) => {
          if (opener.isConnected) {
            e.preventDefault();
            opener.focus();
          }
        }}
      >
        {step.kind === "ask" ? (
          <FileTrustPrompt
            trust={step.trust}
            kind={viewerKind(attachment.media_type)}
            sizeLabel={formatSize(step.trust.size)}
            busy={busy}
            problem={problem}
            onTrust={() => void answer("trusted")}
            onDeny={() => void answer("denied")}
          />
        ) : (
          <>
            <DialogHeader className="shrink-0 pr-10">
              <DialogTitle className="break-all">
                {attachment.file_name}
              </DialogTitle>
              <DialogDescription>
                {`Linked file on the desktop · ${formatSize(attachment.size)}`}
              </DialogDescription>
            </DialogHeader>
            {step.kind === "denied" ? (
              <FileNotOpened
                trust={step.trust}
                onReconsider={() => setStep({ kind: "ask", trust: step.trust })}
              />
            ) : step.kind === "refused" ? (
              <Refused refusal={step.refusal} />
            ) : (
              <p role="status" data-testid="card-file-nowhere">
                {NO_VIEWER}
              </p>
            )}
            <DialogFooter className="shrink-0">
              <DialogClose asChild>
                <Button variant="outline" size="touch">
                  Close
                </Button>
              </DialogClose>
            </DialogFooter>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
