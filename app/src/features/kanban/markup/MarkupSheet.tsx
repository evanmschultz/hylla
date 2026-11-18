/**
 * "What should change?": the small sheet a marked copy is sent from
 * (DL-577, DL-585). It shows the copy, says what it is a copy of, and holds
 * the one composer (DL-540 item 3) with its "To" row and Send. Sent, the copy
 * goes on a new comment on the card, linked to the file it was made from, in
 * the same write as the comment.
 *
 * Where the copy is and how it reaches the desktop is the caller's: on the
 * phone it is uploaded at Send; on the Mac it is already there.
 */

import { Button } from "@/components/ui/button";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { openPdf, type PdfEngine } from "@/features/kanban/pdf/pdfEngine";
import { useFieldDraft } from "@/lib/fieldDraft";
import type {
  HyllaClient,
  LinkRequest,
  MarkupCopySend,
  NotHeld,
  SavedAttachment,
} from "@/lib/hylla";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useTap } from "@/modules/terminal/lib/useTap";
import {
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";
import { formatSize, LinkMark } from "../Attachments";
import {
  COMPOSER_MAX_LINES,
  Composer,
  type SendFailure,
  SendRefused,
  sendFailure,
} from "../Composer";
import { linksInText } from "../LinkPicker";
import { useSendKeys } from "../sendKeys";

/** One marked copy shown in the sheet. */
export interface SheetCopy {
  name: string;
  size: number;
  mediaType: string;
  /**
   * Its bytes, for the picture; read when the sheet opens. Absent where the
   * copy is shown in another app, which the sheet then says.
   */
  read?: () => Promise<Blob>;
}

export interface MarkupSheetProps {
  client: HyllaClient;
  cardId: string;
  /** The card's title, as a link to one of its own comments names it. */
  cardTitle: string;
  /** The file the copies were made from. */
  originalName: string;
  copies: readonly SheetCopy[];
  /** Everyone who may be picked, and who it goes to unless changed. */
  choices: readonly string[];
  defaultTo: readonly string[];
  /** Names the kept text and the comment: one markup, one comment. */
  markupId: string;
  /** Said above the copies, such as where to save on the Mac. */
  notice?: ReactNode;
  /** Whether Send may be pressed for the copies themselves. */
  ready?: boolean;
  /** Why Send cannot save the copies now, said with it and read with it. */
  heldWhy?: string;
  /** What draws a PDF copy's first page; a test passes its own. */
  engine?: PdfEngine;
  /** What Send attaches: each copy on the desktop and its original. */
  upload: () => Promise<MarkupCopySend[]>;
  /**
   * The comment landed, as this node. `told` is what the core said of the
   * names nobody holds, when its answer came back and said something.
   */
  onSent: (nodeId: string, told?: NotHeld) => void;
  onDiscard: () => Promise<void>;
  /** The sheet closed unsent; the copies stay kept. */
  onLater: () => void;
}

/** Where a typed note to go with a marked copy is kept until it is sent. */
export function markupDraftKey(markupId: string): string {
  return `board-markup:${markupId}`;
}

/** The side of the square a copy is shown in, in CSS px (`h-20 w-20`). */
const COPY_SIDE = 80;

/** A PDF copy's first page, drawn from its bytes on the phone. */
function PdfCopyPage({
  copy,
  read,
  engine,
  onFailed,
}: {
  copy: SheetCopy;
  read: () => Promise<Blob>;
  engine: PdfEngine;
  onFailed: (why: string) => void;
}): ReactElement {
  const canvas = useRef<HTMLCanvasElement>(null);
  const failed = useRef(onFailed);
  failed.current = onFailed;
  useEffect(() => {
    let live = true;
    let close = () => {};
    let cancel = () => {};
    (async () => {
      const doc = await engine(await (await read()).arrayBuffer());
      close = () => doc.close();
      if (!live) return close();
      const page = await doc.page(1);
      const target = canvas.current;
      if (!live || target === null) return;
      // Its words are not wanted here: the page is a picture of the copy.
      const drawing = page.draw(
        target,
        document.createElement("div"),
        COPY_SIDE / Math.max(page.width, page.height, 1),
      );
      cancel = () => drawing.cancel();
      await drawing.done;
    })().catch(
      (e: unknown) =>
        live && failed.current(e instanceof Error ? e.message : String(e)),
    );
    return () => {
      live = false;
      cancel();
      close();
    };
  }, [engine, read]);
  return (
    <canvas
      ref={canvas}
      role="img"
      aria-label={`Marked copy ${copy.name}, page 1`}
      className="max-h-full max-w-full object-contain"
    />
  );
}

function CopyPicture({
  copy,
  engine,
}: {
  copy: SheetCopy;
  engine: PdfEngine;
}): ReactElement {
  const [url, setUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const pdf = copy.mediaType === "application/pdf";
  useEffect(() => {
    const read = copy.read;
    if (read === undefined || !copy.mediaType.startsWith("image/")) return;
    let live = true;
    let made: string | null = null;
    read().then(
      (blob) => {
        if (!live) return;
        made = URL.createObjectURL(blob);
        setUrl(made);
      },
      (e: unknown) =>
        live && setFailed(e instanceof Error ? e.message : String(e)),
    );
    return () => {
      live = false;
      if (made !== null) URL.revokeObjectURL(made);
    };
  }, [copy]);
  return (
    <li
      className="flex min-w-0 items-center gap-2"
      data-markup-copy={copy.name}
    >
      <span className="flex h-20 w-20 shrink-0 items-center justify-center overflow-hidden rounded-md border bg-muted">
        {url !== null ? (
          <img
            src={url}
            alt={`Marked copy ${copy.name}`}
            className="h-full w-full object-contain"
          />
        ) : pdf && copy.read !== undefined && failed === null ? (
          <PdfCopyPage
            copy={copy}
            read={copy.read}
            engine={engine}
            onFailed={setFailed}
          />
        ) : (
          <span className="px-1 text-center text-small text-muted-foreground">
            {copy.read === undefined
              ? "In Preview"
              : failed !== null
                ? "Can't show"
                : "…"}
          </span>
        )}
      </span>
      <span className="flex min-w-0 flex-col text-body">
        <span className="flex min-w-0 items-center gap-1">
          <LinkMark size={14} />
          <span className="truncate">{copy.name}</span>
        </span>
        <span className="text-small text-muted-foreground">
          {formatSize(copy.size)}
        </span>
      </span>
    </li>
  );
}

export function MarkupSheet({
  client,
  cardId,
  cardTitle,
  originalName,
  copies,
  choices,
  defaultTo,
  markupId,
  notice,
  ready = true,
  heldWhy,
  engine = openPdf,
  upload,
  onSent,
  onDiscard,
  onLater,
}: MarkupSheetProps): ReactElement {
  const [text, setText, draftSent] = useFieldDraft(markupDraftKey(markupId));
  const [to, setTo] = useState<string[]>(() => [...defaultTo]);
  // What the text links and mentions, sent beside it (DL-644, DL-681).
  const [links, setLinks] = useState<LinkRequest[]>([]);
  const [files, setFiles] = useState<SavedAttachment[]>([]);
  const [sending, setSending] = useState(false);
  const [failure, setFailure] = useState<SendFailure | null>(null);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const inFlight = useRef(false);
  // Uploaded once per open sheet, so a send tried again sends no second copy.
  const uploaded = useRef<MarkupCopySend[] | null>(null);
  // The first send goes under the markup's id, which its copies are saved for,
  // so they settle as it lands. Changed words take a key of their own.
  const keys = useSendKeys(markupId);
  const sendable =
    ready && heldWhy === undefined && text.trim() !== "" && !sending;
  const phone = isPhoneBuild();

  const send = async (): Promise<void> => {
    if (inFlight.current || !sendable) return;
    if (to.length === 0) return;
    inFlight.current = true;
    setSending(true);
    setFailure(null);
    try {
      uploaded.current ??= await upload();
      const copies = uploaded.current;
      const sentTo = [...to];
      const paths = files.map((f) => f.path);
      const sentLinks = linksInText(text, links);
      // Only an answer from the core can say it; a send found saved has none.
      let told: NotHeld | undefined;
      const nodeId = await keys.send(
        { text, to: sentTo, files: paths, links: sentLinks },
        async (key) => {
          const outcome = await client.kanbanCardComment(
            cardId,
            key,
            text,
            sentTo,
            paths,
            copies,
            sentLinks,
          );
          told = outcome.not_held;
          return outcome.node_id;
        },
      );
      draftSent();
      onSent(nodeId, told);
    } catch (err) {
      setFailure(sendFailure(err));
    } finally {
      inFlight.current = false;
      setSending(false);
    }
  };

  const discard = async (): Promise<void> => {
    setSending(true);
    try {
      await onDiscard();
      draftSent();
    } catch (err) {
      setFailure(sendFailure(err));
      setSending(false);
    }
  };
  // On a finger's lift, as Send is: a press that took focus off the box put
  // the keyboard away and moved the button out from under the finger.
  const askDiscard = useTap(() => setConfirmDiscard(true));
  const keepIt = useTap(() => setConfirmDiscard(false));
  const discardNow = useTap(() => void discard());
  const keepFocus = (e: MouseEvent): void => e.preventDefault();

  return (
    <Sheet open onOpenChange={(open) => !open && !sending && onLater()}>
      <SheetContent
        side="bottom"
        data-testid="markup-sheet"
        className="mx-auto max-h-[92dvh] w-full max-w-2xl overflow-y-auto"
      >
        <SheetHeader className="pr-16 pb-2">
          <SheetTitle>What should change?</SheetTitle>
          <SheetDescription>
            {copies.length === 1
              ? "Marked copy"
              : `${copies.length} marked copies`}{" "}
            of {originalName}
          </SheetDescription>
        </SheetHeader>
        <div className="flex flex-col gap-3 px-6 pb-6">
          {notice}
          <ul aria-label="Marked copies" className="flex flex-col gap-2">
            {copies.map((c) => (
              <CopyPicture key={c.name} copy={c} engine={engine} />
            ))}
          </ul>
          <Composer
            client={client}
            testId="markup-comment-form"
            label="Comment"
            recipients={{ picked: to, choices, onChange: setTo }}
            linking={{ links, setLinks, cardId, cardTitle }}
            text={text}
            setText={setText}
            files={files}
            setFiles={setFiles}
            filesLabel="Files sent with your comment"
            filesTestId="markup-comment-files"
            sending={sending}
            sendable={sendable}
            sendLabel={sending ? "Sending…" : "Send"}
            heldWhy={heldWhy}
            onSend={() => void send()}
            previewOf="your comment"
            previewUnder={3}
            maxLines={COMPOSER_MAX_LINES}
            notices={
              failure !== null && (
                <SendRefused
                  what="Comment"
                  kept="Your drawing and text are kept."
                  failure={failure}
                  onDismiss={() => setFailure(null)}
                />
              )
            }
          />
          {confirmDiscard ? (
            <fieldset className="m-0 flex flex-wrap items-center gap-2 border-0 p-0">
              <legend className="float-left mr-2 text-label">
                Discard the marked copy?
              </legend>
              <Button
                type="button"
                variant="destructive"
                size={phone ? "touch" : "sm"}
                disabled={sending}
                onMouseDown={keepFocus}
                {...discardNow}
              >
                Discard
              </Button>
              <Button
                type="button"
                variant="outline"
                size={phone ? "touch" : "sm"}
                disabled={sending}
                onMouseDown={keepFocus}
                {...keepIt}
              >
                Keep it
              </Button>
            </fieldset>
          ) : (
            <div>
              <Button
                type="button"
                variant="ghost"
                size={phone ? "touch" : "sm"}
                disabled={sending}
                onMouseDown={keepFocus}
                {...askDiscard}
              >
                Discard markup
              </Button>
            </div>
          )}
        </div>
      </SheetContent>
    </Sheet>
  );
}
