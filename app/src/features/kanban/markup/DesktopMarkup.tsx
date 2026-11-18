/**
 * Marking up on the desktop (DL-585 item 3). The app has no markup tools of
 * its own, so "Mark up" saves a copy beside the file and opens it in
 * Preview: "Save there, then press Send here." Send waits until the copy's
 * bytes change, which is the person having saved it, and attaches it only
 * then, linked to the file it was made from.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { More } from "@/components/ui/fold-more";
import type {
  HyllaClient,
  KanbanAttachment,
  NotHeld,
  SavedAttachment,
} from "@/lib/hylla";
import { type ReactElement, useEffect, useMemo, useState } from "react";
import { create } from "zustand";
import { newKey } from "../Composer";
import { MarkupSheet, type SheetCopy } from "./MarkupSheet";

/** How often an open sheet looks whether the copy was saved. */
const SAVED_POLL_MS = 1500;

interface Draft {
  id: string;
  cardId: string;
  original: KanbanAttachment;
  copy: SavedAttachment;
  /** Why Preview did not open, when it did not. */
  notOpened: string | null;
}

interface DesktopMarkup {
  draft: Draft | null;
  /** Why a copy could not be made, by card. */
  failed: { cardId: string; fileName: string; message: string } | null;
  begin: (
    client: HyllaClient,
    cardId: string,
    a: KanbanAttachment,
  ) => Promise<void>;
  clear: () => void;
  dismiss: () => void;
}

function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export const useDesktopMarkup = create<DesktopMarkup>((set) => ({
  draft: null,
  failed: null,
  begin: async (client, cardId, a) => {
    set({ failed: null });
    // The copy is saved for this send; one it never links is removed.
    const id = newKey();
    let copy: SavedAttachment;
    try {
      copy = await client.markupCopy(a.attachment_id, id);
    } catch (e) {
      set({ failed: { cardId, fileName: a.file_name, message: messageOf(e) } });
      return;
    }
    let notOpened: string | null = null;
    try {
      await client.markupOpenElsewhere(copy.path);
    } catch (e) {
      notOpened = messageOf(e);
    }
    set({ draft: { id, cardId, original: a, copy, notOpened } });
  },
  clear: () => set({ draft: null }),
  dismiss: () => set({ failed: null }),
}));

/** Why a file on card `cardId` could not be copied for markup. */
export function DesktopMarkupStatus({
  cardId,
}: {
  cardId: string;
}): ReactElement | null {
  const failed = useDesktopMarkup((s) => s.failed);
  const dismiss = useDesktopMarkup((s) => s.dismiss);
  if (failed === null || failed.cardId !== cardId) return null;
  return (
    <Alert variant="destructive" data-tone="error">
      <AlertTitle>Can't mark up {failed.fileName}</AlertTitle>
      <AlertDescription>
        <div>{failed.message}</div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="mt-2"
          onClick={dismiss}
        >
          Dismiss
        </Button>
      </AlertDescription>
    </Alert>
  );
}

/** Says where to mark up, and whether the copy has been saved there yet. */
function SaveThere({
  client,
  draft,
  saved,
}: {
  client: HyllaClient;
  draft: Draft;
  saved: boolean;
}): ReactElement {
  const [problem, setProblem] = useState<string | null>(draft.notOpened);
  return (
    <Alert data-testid="markup-save-there">
      <AlertTitle>Save there, then press Send here.</AlertTitle>
      <AlertDescription>
        <div>
          {problem === null
            ? `${draft.copy.file_name} is open in Preview. Mark it up and save.`
            : `Preview did not open. Open the copy in Preview yourself, mark it up and save.`}
        </div>
        <div
          role="status"
          data-testid="markup-saved"
          className="mt-1 text-foreground"
        >
          {saved ? "Saved. Ready to send." : "Not saved in Preview yet."}
        </div>
        {problem !== null && (
          <More title="Where the copy is">
            <div className="[overflow-wrap:anywhere]">{draft.copy.path}</div>
            <div className="mt-1">{problem}</div>
          </More>
        )}
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="mt-2"
          onClick={() =>
            client.markupOpenElsewhere(draft.copy.path).then(
              () => setProblem(null),
              (e: unknown) => setProblem(messageOf(e)),
            )
          }
        >
          Open in Preview again
        </Button>
      </AlertDescription>
    </Alert>
  );
}

/**
 * The sheet for the copy being marked up in Preview, when it was made on
 * card `cardId`.
 */
export function DesktopMarkupSheet({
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
  /** As {@link MarkupSheet}'s `onSent`. */
  onSent: (nodeId: string, told?: NotHeld) => void;
}): ReactElement | null {
  const draft = useDesktopMarkup((s) => s.draft);
  const clear = useDesktopMarkup((s) => s.clear);
  const [now, setNow] = useState<SavedAttachment | null>(null);
  const shown = draft !== null && draft.cardId === cardId ? draft : null;
  useEffect(() => {
    if (shown === null) return;
    let live = true;
    const look = () =>
      client.markupCopyNow(shown.copy.path).then(
        (read) => live && setNow(read),
        // Read again on the next look: Preview may be writing it now.
        () => undefined,
      );
    void look();
    const timer = setInterval(look, SAVED_POLL_MS);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [client, shown]);
  const current = now ?? shown?.copy ?? null;
  const copies = useMemo<SheetCopy[]>(
    () =>
      shown === null || current === null
        ? []
        : [
            {
              name: current.file_name,
              size: current.size,
              mediaType: current.media_type,
            },
          ],
    [shown, current],
  );
  if (shown === null) return null;
  const saved = now !== null && now.sha256 !== shown.copy.sha256;
  return (
    <MarkupSheet
      key={shown.id}
      client={client}
      cardId={cardId}
      cardTitle={cardTitle}
      originalName={shown.original.file_name}
      copies={copies}
      choices={choices}
      defaultTo={defaultTo}
      markupId={shown.id}
      ready={saved}
      notice={<SaveThere client={client} draft={shown} saved={saved} />}
      upload={async () => [
        {
          path: shown.copy.path,
          original: {
            kind: "attachment",
            attachment_id: shown.original.attachment_id,
          },
        },
      ]}
      onSent={(nodeId, told) => {
        clear();
        onSent(nodeId, told);
      }}
      onDiscard={async () => clear()}
      onLater={clear}
    />
  );
}
