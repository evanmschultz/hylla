/**
 * Marking up on the phone (DL-577, DL-585): the "What should change?" sheet
 * for a copy Apple's viewer saved, what the card says while the file opens,
 * and the board's offer to send a copy a kill left behind.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  type HyllaClient,
  HyllaClientError,
  type MarkupCopySend,
  type NotHeld,
} from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { Cancel01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { type ReactElement, useEffect, useMemo, useState } from "react";
import { MarkupSheet, type SheetCopy } from "./MarkupSheet";
import { useMarkupStore } from "./markupStore";
import { copyMediaType, type PhoneMarkup, readCopy } from "./phoneMarkup";

/** Said where a copy cannot be saved because nothing says where. */
const NO_FOLDER =
  "Hylla does not know where to save the marked copy. Choose a project with the + under a card, then press Send again.";

/**
 * A desktop refusal of a copy, reworded for the phone: the desktop's own
 * words ask for what only the Mac can do, so these say it is the Mac's to do
 * and how. Branches on the refusal's typed fields, never its words.
 */
function onTheMac(e: unknown): unknown {
  if (!(e instanceof HyllaClientError) || e.body === undefined) return e;
  const open = e.body.open_folder;
  const choose = e.body.choose_folder_for;
  const words =
    typeof open === "string"
      ? `The folder ${open} isn't open there. On your Mac, open it in Hylla, then press Send again.`
      : typeof choose === "string"
        ? // Holds both when no folder is chosen and when the chosen one is
          // outside the project's .hylla: the desktop asks the same of each.
          `Files from ${choose} need a folder inside its .hylla folder. On your Mac, add a file to a card and choose one there when Hylla asks, then press Send again.`
        : null;
  if (words === null) return e;
  return new HyllaClientError(
    e.kind,
    `Hylla on your Mac can't save this copy. ${words}`,
    { status: e.status, cause: e, body: e.body },
  );
}

/**
 * Each kept copy saved on the desktop, then linked to its original. The
 * desktop puts it where the original's project keeps new files, its
 * `.hylla/attachments` folder unless another is chosen; the original's folder
 * only names that project. Each is saved for this markup's comment: a send
 * dropped before the comment landed and tried again, even after a relaunch,
 * gets the copy the desktop already holds, and one the comment never links is
 * removed there.
 */
async function uploadCopies(
  client: HyllaClient,
  markup: PhoneMarkup,
  fallbackFolder: string | null,
): Promise<MarkupCopySend[]> {
  const folder = markup.folder !== "" ? markup.folder : fallbackFolder;
  if (folder === null) throw new Error(NO_FOLDER);
  const sent: MarkupCopySend[] = [];
  for (const copy of markup.copies) {
    const blob = await readCopy(markup.id, copy.name);
    const saved = await client
      .attachmentSave(folder, blob, copy.name, markup.id)
      .catch((e: unknown) => {
        throw onTheMac(e);
      });
    sent.push({
      path: saved.path,
      original: { kind: "attachment", attachment_id: markup.attachment_id },
    });
  }
  return sent;
}

/** Said while nothing says where a copy is saved, before any Send. */
const NO_FOLDER_YET =
  "Hylla does not know where to save the marked copy. Choose a project with the + below.";

/**
 * Why Send cannot save the copy now, asked of the desktop before any press:
 * no folder to save it in, or one not open in Hylla on the Mac. `undefined`
 * while the answer is yes or not known yet; a press then is answered as any
 * send is. Asked again each time the app comes back to the front, as after
 * the person opened the folder on the Mac.
 */
function useSendHeld(
  client: HyllaClient,
  folder: string | null,
): string | undefined {
  const [held, setHeld] = useState<string | undefined>(undefined);
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    const again = () => setAsked((n) => n + 1);
    const onShown = () => {
      if (document.visibilityState === "visible") again();
    };
    window.addEventListener("focus", again);
    document.addEventListener("visibilitychange", onShown);
    return () => {
      window.removeEventListener("focus", again);
      document.removeEventListener("visibilitychange", onShown);
    };
  }, []);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `asked` is the trigger to ask again.
  useEffect(() => {
    if (folder === null) {
      setHeld(NO_FOLDER_YET);
      return;
    }
    let live = true;
    client.attachmentPlace(folder).then(
      () => live && setHeld(undefined),
      (e: unknown) => {
        if (!live) return;
        const open =
          e instanceof HyllaClientError ? e.body?.open_folder : undefined;
        setHeld(
          typeof open === "string"
            ? `Hylla on your Mac can't save this copy. The folder ${open} isn't open there. On your Mac, open it in Hylla, then come back here.`
            : undefined,
        );
      },
    );
    return () => {
      live = false;
    };
  }, [client, folder, asked]);
  return held;
}

/**
 * The sheet for the copy being sent, when it was made on card `cardId`.
 *
 * @param onSent the comment landed, as this node, with what the core told of
 *   the names nobody holds when it told something
 */
export function PhoneMarkupSheet({
  client,
  cardId,
  cardTitle,
  choices,
  defaultTo,
  onSent,
}: {
  client: HyllaClient;
  cardId: string;
  cardTitle: string;
  choices: readonly string[];
  defaultTo: readonly string[];
  onSent: (nodeId: string, told?: NotHeld) => void;
}): ReactElement | null {
  const markup = useMarkupStore((s) =>
    s.sending === null
      ? null
      : (s.pending.find((m) => m.id === s.sending) ?? null),
  );
  const later = useMarkupStore((s) => s.later);
  const forget = useMarkupStore((s) => s.forget);
  const workingFolder = useWorkingFolder((s) => s.folder);
  const copies = useMemo<SheetCopy[]>(
    () =>
      markup === null
        ? []
        : markup.copies.map((c) => ({
            name: c.name,
            size: c.size,
            mediaType: copyMediaType(c.name),
            read: () => readCopy(markup.id, c.name),
          })),
    [markup],
  );
  const folder =
    markup === null
      ? null
      : markup.folder !== ""
        ? markup.folder
        : workingFolder;
  const held = useSendHeld(client, folder);
  if (markup === null || markup.card_id !== cardId) return null;
  return (
    <MarkupSheet
      key={markup.id}
      client={client}
      cardId={cardId}
      cardTitle={cardTitle}
      originalName={markup.file_name}
      copies={copies}
      choices={choices}
      defaultTo={defaultTo}
      markupId={markup.id}
      heldWhy={held}
      upload={() => uploadCopies(client, markup, workingFolder)}
      onSent={(nodeId, told) => {
        // Sent: the phone's copy is no longer needed. A forget that fails
        // leaves it offered again, and sending it again is refused as saved.
        forget(markup.id).catch((e: unknown) =>
          console.error("[hylla] a sent marked copy was not forgotten:", e),
        );
        onSent(nodeId, told);
      }}
      onDiscard={() => forget(markup.id)}
      onLater={later}
    />
  );
}

/** What card `cardId` says while its file opens for markup, or why it did not. */
export function MarkupStatus({
  cardId,
}: {
  cardId: string;
}): ReactElement | null {
  const step = useMarkupStore((s) => s.step);
  const dismiss = useMarkupStore((s) => s.dismiss);
  if (step.kind === "idle" || step.cardId !== cardId) return null;
  if (step.kind === "failed") {
    return (
      <Alert
        variant="destructive"
        data-tone="error"
        className="flex items-start gap-2"
      >
        <div className="min-w-0 flex-1">
          <AlertTitle>Can't mark up {step.fileName}</AlertTitle>
          <AlertDescription>{step.message}</AlertDescription>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon-touch"
          aria-label="Dismiss this error"
          onClick={dismiss}
        >
          <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
        </Button>
      </Alert>
    );
  }
  return (
    <p
      role="status"
      data-testid="markup-status"
      className="text-body text-muted-foreground"
    >
      {step.kind === "reading"
        ? `Opening ${step.fileName}…`
        : `Marking up ${step.fileName}`}
    </p>
  );
}

/**
 * The offer for every marked copy not yet sent, read from the phone: Send
 * opens the "What should change?" sheet again, Discard asks first. On the
 * board it lists every card's copies and Send opens the card; on a card it
 * lists that card's copies whose sheet is closed, so a sheet closed by
 * mistake (a Done pressed twice) opens again where the file is.
 *
 * @param cardId the card whose copies are offered; every card's when absent
 * @param onOpenCard opens the card a copy was made on, from the board
 */
export function UnsentMarkup({
  cardId,
  onOpenCard,
}: {
  cardId?: string;
  onOpenCard?: (cardId: string) => void;
}): ReactElement | null {
  const all = useMarkupStore((s) => s.pending);
  const sending = useMarkupStore((s) => s.sending);
  const load = useMarkupStore((s) => s.load);
  const resume = useMarkupStore((s) => s.resume);
  const forget = useMarkupStore((s) => s.forget);
  const [asking, setAsking] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  // The board reads what the phone keeps; a card offers what is already read,
  // which holds every copy opened from it since.
  useEffect(() => {
    if (cardId !== undefined) return;
    load().catch((e: unknown) =>
      setProblem(e instanceof Error ? e.message : String(e)),
    );
  }, [load, cardId]);
  const pending =
    cardId === undefined
      ? all
      : all.filter((m) => m.card_id === cardId && m.id !== sending);
  if (pending.length === 0 && problem === null) return null;
  return (
    <section
      aria-label="Unsent markup"
      data-testid="unsent-markup"
      className="flex flex-col gap-2"
    >
      {problem !== null && (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Can't read unsent markup</AlertTitle>
          <AlertDescription>{problem}</AlertDescription>
        </Alert>
      )}
      {pending.map((m) => (
        <Alert key={m.id} data-markup-id={m.id}>
          <AlertTitle>Unsent markup: {m.file_name}</AlertTitle>
          <AlertDescription>
            <div className="mt-1 flex flex-wrap items-center gap-2">
              {asking === m.id ? (
                <>
                  <span className="text-foreground">Discard it?</span>
                  <Button
                    type="button"
                    variant="destructive"
                    size="touch"
                    onClick={() => {
                      setAsking(null);
                      forget(m.id).catch((e: unknown) =>
                        setProblem(e instanceof Error ? e.message : String(e)),
                      );
                    }}
                  >
                    Discard
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="touch"
                    onClick={() => setAsking(null)}
                  >
                    Keep it
                  </Button>
                </>
              ) : (
                <>
                  <Button
                    type="button"
                    size="touch"
                    onClick={() => {
                      resume(m.id);
                      onOpenCard?.(m.card_id);
                    }}
                  >
                    Send
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="touch"
                    onClick={() => setAsking(m.id)}
                  >
                    Discard
                  </Button>
                </>
              )}
            </div>
          </AlertDescription>
        </Alert>
      ))}
    </section>
  );
}
