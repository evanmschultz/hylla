/**
 * Files a card points at, and the viewer that shows one.
 *
 * An attachment is a REFERENCE to a file on the desktop. Its bytes arrive by
 * attachment id only, over the same client on desktop and phone, and live in
 * memory as blobs until the card closes; nothing is written.
 *
 * The desktop holds a file's bytes back until the person has said they
 * trust that file, so the first open of a file asks, in the viewer's own
 * window, and a thumbnail of a file not yet trusted stays empty.
 *
 * Images show as thumbnails, everything else as a chip. Opening one shows a
 * viewer that reads the file afresh, so a file changed or deleted since the
 * card opened says so at once. Images, text and PDFs all render in Hylla, on
 * the desktop and the phone alike, and closing the viewer returns to the
 * card. No file is handed to another app: any other type is refused in plain
 * words, because an app's default handler can run a script or an installer.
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
import { ArrowRight01Icon, Link01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  createContext,
  type ReactElement,
  type RefObject,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { PdfView } from "./pdf/PdfView";

/** How the viewer shows a media type. */
export type AttachmentView = "image" | "text" | "pdf" | "other";

export function attachmentView(mediaType: string): AttachmentView {
  const type = mediaType.toLowerCase();
  if (type.startsWith("image/")) return "image";
  if (type.startsWith("text/") || type === "application/json") return "text";
  if (type === "application/pdf") return "pdf";
  return "other";
}

/** Said once beside a card's files, so no one takes them for copies. */
export const LINK_NOTE = "Links to files on the desktop. Nothing is copied.";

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

/** Said when a type is not one Hylla shows. */
export const NOT_SHOWN =
  "Hylla shows images, text and PDF files. This file is another type, so Hylla does not open it.";

/** A size a reader takes in at a glance. */
export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * Why a file could not be shown. `message` is the short sentence; `detail`,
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

function refusalOf(e: unknown): Refusal {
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

/** What the viewer shows for one file, read afresh. */
export type Viewed =
  | { kind: "image"; url: string }
  | { kind: "text"; text: string }
  | { kind: "pdf"; data: ArrayBuffer }
  /** The desktop sent no bytes: the person has not trusted this file. */
  | { kind: "ask"; trust: AttachmentTrust }
  | { kind: "refused"; refusal: Refusal };

/**
 * Attachment bytes while a card is open. A thumbnail reads its file once;
 * the viewer reads it again every time it opens, so a file changed or
 * deleted since the card opened is caught on the next view.
 */
export interface AttachmentStore {
  /** A thumbnail's image, read once per card open. */
  url(a: KanbanAttachment): Promise<string>;
  /** The file as the viewer shows it, read now. */
  view(a: KanbanAttachment): Promise<Viewed>;
  /** Saves the person's answer to "trust this file?". */
  decide(
    a: KanbanAttachment,
    decision: "trusted" | "denied",
  ): Promise<AttachmentTrust>;
  /**
   * Releases one image the viewer showed. Every view reads afresh, so
   * without this each view of a large image stays in memory until the card
   * closes.
   */
  release(url: string): void;
  /** Releases every blob URL; the store answers nothing after. */
  dispose(): void;
}

export function createAttachmentStore(client: HyllaClient): AttachmentStore {
  const thumbnails = new Map<string, Promise<string>>();
  const minted: string[] = [];
  let disposed = false;
  const bytesOf = (a: KanbanAttachment): Promise<ArrayBuffer> =>
    client.attachmentRead(a.attachment_id, a.size);
  const read = async (a: KanbanAttachment): Promise<Blob> =>
    new Blob([await bytesOf(a)], { type: a.media_type });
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
    async view(a) {
      const shown = attachmentView(a.media_type);
      if (shown === "other") {
        return { kind: "refused", refusal: { message: NOT_SHOWN } };
      }
      try {
        // A PDF is shown from the linked file's own bytes, held in memory: no
        // blob URL, because nothing but Hylla's viewer is given them.
        if (shown === "pdf") return { kind: "pdf", data: await bytesOf(a) };
        const b = await read(a);
        return shown === "image"
          ? { kind: "image", url: mint(b) }
          : { kind: "text", text: await b.text() };
      } catch (e) {
        const trust = trustAsked(e);
        if (trust === undefined) throw e;
        return { kind: "ask", trust };
      }
    },
    decide(a, decision) {
      return client.attachmentTrustSet(a.attachment_id, decision);
    },
    release(url) {
      const at = minted.indexOf(url);
      if (at < 0) return;
      minted.splice(at, 1);
      URL.revokeObjectURL(url);
    },
    dispose() {
      disposed = true;
      for (const url of minted) URL.revokeObjectURL(url);
      minted.length = 0;
      thumbnails.clear();
    },
  };
}

interface AttachmentHost {
  store: AttachmentStore | null;
  /** `opener` is the control that asked, so closing the viewer lands there. */
  open: (a: KanbanAttachment, opener: HTMLElement) => void;
  /** Goes up each time the person answers "trust this file?". */
  answers: number;
  /** Called once an answer is saved, so a thumbnail held back reads again. */
  answered: () => void;
}

/** The file on show and the control that opened it. */
export interface Viewing {
  attachment: KanbanAttachment;
  opener: HTMLElement;
}

/** Provided by the card panel, so any entry in the thread can list its files. */
export const AttachmentContext = createContext<AttachmentHost | null>(null);

type Loaded<T> =
  | { kind: "loading" }
  | { kind: "ready"; value: T }
  | { kind: "failed"; refusal: Refusal };

/**
 * `release`, when given, frees each loaded value once nothing shows it: when
 * the component goes, and at once for a load that finished after it went,
 * such as StrictMode's throwaway mount.
 */
function useLoaded<T>(
  load: ((store: AttachmentStore) => Promise<T>) | null,
  store: AttachmentStore | null,
  key: string,
  release?: (store: AttachmentStore, value: T) => void,
): Loaded<T> {
  const [state, setState] = useState<{ key: string; loaded: Loaded<T> }>({
    key,
    loaded: { kind: "loading" },
  });
  // `load` and `release` are rebuilt every render; `key` names what they act on.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` stands for `load` and `release`
  useEffect(() => {
    if (store === null || load === null) return;
    let live = true;
    let shown: { value: T } | null = null;
    load(store).then(
      (value) => {
        if (!live) {
          release?.(store, value);
          return;
        }
        shown = { value };
        setState({ key, loaded: { kind: "ready", value } });
      },
      (e: unknown) =>
        live &&
        setState({ key, loaded: { kind: "failed", refusal: refusalOf(e) } }),
    );
    return () => {
      live = false;
      if (shown !== null) release?.(store, shown.value);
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
          <span className="px-1 text-center text-xs text-muted-foreground">
            {src.kind === "loading"
              ? "Loading…"
              : src.refusal.trust === undefined
                ? "Can't show"
                : "Not opened yet"}
          </span>
        )}
      </span>
      <span className="flex min-w-0 items-center gap-1 text-xs">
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
      className="flex min-h-11 max-w-full items-center gap-2 rounded-md border px-2 py-1 text-left text-sm hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring"
    >
      <LinkMark size={16} />
      <span className="truncate underline underline-offset-2">
        {a.file_name}
      </span>
      <span className="shrink-0 text-xs text-muted-foreground">
        {formatSize(a.size)}
      </span>
    </button>
  );
}

/** One node's files: image thumbnails first, then chips. */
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
    <ul aria-label="Attached files" className="flex flex-wrap gap-2">
      {images.map((a) => (
        <li key={a.attachment_id}>
          <Thumbnail a={a} />
        </li>
      ))}
      {others.map((a) => (
        <li key={a.attachment_id} className="max-w-full">
          <Chip a={a} />
        </li>
      ))}
    </ul>
  );
}

/** The file as the viewer's read found it. */
function ViewerBody({
  a,
  loaded,
  scroller,
  controls,
  onReconsider,
}: {
  a: KanbanAttachment;
  loaded: Loaded<Viewed>;
  /** The viewer's scrolling region, which a PDF's pages are fitted to. */
  scroller: RefObject<HTMLElement | null>;
  /** The place above that region for a file's own controls. */
  controls: HTMLElement | null;
  /** Asks "trust this file?" again for a file the person refused. */
  onReconsider: () => void;
}): ReactElement {
  if (loaded.kind === "loading") {
    return <p role="status">Loading…</p>;
  }
  if (loaded.kind === "failed") return <Refused refusal={loaded.refusal} />;
  const shown = loaded.value;
  switch (shown.kind) {
    case "refused":
      return <Refused refusal={shown.refusal} />;
    case "ask":
      return <FileNotOpened trust={shown.trust} onReconsider={onReconsider} />;
    case "image":
      return (
        <img
          src={shown.url}
          alt={a.file_name}
          data-testid="attachment-image"
          className="max-h-[70vh] w-full rounded-md object-contain"
        />
      );
    case "pdf":
      return (
        <PdfView data={shown.data} scroller={scroller} controls={controls} />
      );
    case "text":
      return (
        <pre
          data-testid="attachment-text"
          className="rounded-md bg-muted p-3 text-sm break-words whitespace-pre-wrap"
        >
          {shown.text}
        </pre>
      );
  }
}

/**
 * The short reason, always; the full text, with the file's path, only when
 * the reader opens "More". Native `details`, so keyboard and screen readers
 * get it without extra wiring.
 */
function Refused({ refusal }: { refusal: Refusal }): ReactElement {
  return (
    <Alert variant="destructive" data-tone="error">
      <AlertTitle>Can't open this file</AlertTitle>
      <AlertDescription>
        <div>{refusal.message}</div>
        {refusal.detail !== undefined && (
          <details data-testid="attachment-refusal-more" className="group mt-1">
            {/* inline-flex drops the native marker, so the chevron shows it opens. */}
            <summary className="inline-flex min-h-6 cursor-pointer items-center gap-1 rounded-sm underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-ring">
              <HugeiconsIcon
                icon={ArrowRight01Icon}
                size={14}
                strokeWidth={2.25}
                aria-hidden="true"
                data-testid="attachment-refusal-more-chevron"
                className="shrink-0 transition-transform group-open:rotate-90 motion-reduce:transition-none"
              />
              More
            </summary>
            <div className="mt-1 break-all whitespace-pre-line">
              {refusal.detail}
            </div>
          </details>
        )}
      </AlertDescription>
    </Alert>
  );
}

/**
 * The viewer for one attachment; closing it returns to the card, with focus
 * on the file that opened it. The viewer is opened by state, not by a Radix
 * trigger, so Radix alone would drop focus to the page body on close.
 *
 * Only the file scrolls. The title and "Back to card" stay in view at any
 * window size, so the way out is never below the fold.
 */
export function AttachmentViewer({
  viewing,
  onClose,
}: {
  viewing: Viewing | null;
  onClose: () => void;
}): ReactElement {
  return (
    <Dialog open={viewing !== null} onOpenChange={(o) => !o && onClose()}>
      {viewing !== null && (
        // Keyed by file, so each open is a new read and a new question.
        <ViewerWindow
          key={viewing.attachment.attachment_id}
          viewing={viewing}
          onClose={onClose}
        />
      )}
    </Dialog>
  );
}

/**
 * One open of one file: the file once the person trusts it, and the "trust
 * this file?" question in the same window until then. While the question is
 * up nothing of the file is on the page, because the desktop sent none of it.
 */
function ViewerWindow({
  viewing,
  onClose,
}: {
  viewing: Viewing;
  onClose: () => void;
}): ReactElement {
  const attachment = viewing.attachment;
  const host = useContext(AttachmentContext);
  const store = host?.store ?? null;
  const scroller = useRef<HTMLElement>(null);
  // State, not a ref: the file's view must render again once this exists.
  const [controls, setControls] = useState<HTMLElement | null>(null);
  // Goes up when the person trusts the file, so it is read again.
  const [reads, setReads] = useState(0);
  const [reconsidering, setReconsidering] = useState(false);
  const [busy, setBusy] = useState(false);
  // Set and read in the same tick: a double press lands before React shows
  // the buttons as waiting, and one answer must be saved once.
  const saving = useRef(false);
  const [problem, setProblem] = useState<string | null>(null);
  const loaded = useLoaded<Viewed>(
    (s) => s.view(attachment),
    store,
    `${attachment.attachment_id}:${reads}`,
    (s, shown) => {
      if (shown.kind === "image") s.release(shown.url);
    },
  );
  const view = attachmentView(attachment.media_type);
  const held =
    loaded.kind === "ready" && loaded.value.kind === "ask"
      ? loaded.value.trust
      : null;
  // A file the person refused says so calmly; it asks only when they ask it to.
  const asking =
    held !== null &&
    view !== "other" &&
    (held.state !== "denied" || reconsidering)
      ? { trust: held, kind: view satisfies FileViewerKind }
      : null;

  const answer = async (decision: "trusted" | "denied"): Promise<void> => {
    if (saving.current || store === null) return;
    saving.current = true;
    setBusy(true);
    setProblem(null);
    try {
      await store.decide(attachment, decision);
      host?.answered();
      if (decision === "denied") {
        onClose();
        return;
      }
      setReconsidering(false);
      setReads((n) => n + 1);
    } catch (e) {
      setProblem(e instanceof Error ? e.message : String(e));
    } finally {
      saving.current = false;
      setBusy(false);
    }
  };

  return (
    <DialogContent
      data-testid="attachment-viewer"
      data-attachment-id={attachment.attachment_id}
      data-mode={asking === null ? "file" : "ask"}
      // Nearly edge to edge on a phone: a page of a PDF fitted to a narrower
      // viewer is too small to read. A few lines about a file that is not
      // shown keep a dialog's own width.
      className={`flex max-h-[92vh] flex-col overflow-hidden max-sm:max-w-[calc(100%-1rem)] max-sm:px-3 ${
        held === null ? "sm:max-w-3xl" : ""
      }`}
      onCloseAutoFocus={(e) => {
        const opener = viewing.opener;
        if (opener.isConnected) {
          e.preventDefault();
          opener.focus();
        }
      }}
    >
      {asking !== null ? (
        <FileTrustPrompt
          trust={asking.trust}
          kind={asking.kind}
          sizeLabel={formatSize(asking.trust.size)}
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
              {`Linked file on the desktop · ${attachment.media_type} · ${formatSize(attachment.size)}`}
            </DialogDescription>
          </DialogHeader>
          <div
            ref={setControls}
            data-testid="attachment-viewer-controls"
            // Takes back the dialog's gap below it, so a file's controls sit
            // right on the file and an empty one adds no space.
            className="-mb-6 shrink-0"
          />
          <section
            ref={scroller}
            data-testid="attachment-viewer-body"
            aria-label={`${attachment.file_name} contents`}
            // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll
            tabIndex={0}
            // Both ways: a zoomed PDF page is wider than the viewer.
            className="min-h-0 flex-1 overflow-auto rounded-md focus-visible:outline-2 focus-visible:outline-ring"
          >
            <ViewerBody
              a={attachment}
              loaded={loaded}
              scroller={scroller}
              controls={controls}
              onReconsider={() => setReconsidering(true)}
            />
          </section>
          <DialogFooter className="shrink-0">
            <DialogClose asChild>
              <Button variant="outline">Back to card</Button>
            </DialogClose>
          </DialogFooter>
        </>
      )}
    </DialogContent>
  );
}
