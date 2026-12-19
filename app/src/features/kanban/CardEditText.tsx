/**
 * The person goes on writing a card they made, a draft above all, from any
 * device: its title and text change as one edit, sent with the version the
 * person had when they began, so a change another device made meanwhile is
 * refused, never written over (DL-635 item 6). What they type is kept on
 * this device as they type it (`cardEditDraft.ts`), until it is saved, or
 * they throw it away with Cancel or Discard them. Escape, a press outside,
 * the close button and the card closing may be accidents, so they keep it.
 * Only who made a card may change its words; the desktop refuses anyone
 * else, and this offers no one else.
 */

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { fieldPaused, useBoxChanges, warnNotKept } from "@/lib/fieldDraft";
import {
  type CardChangeOutcome,
  type HyllaClient,
  HyllaClientError,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { type ReactElement, useId, useRef, useState } from "react";
import {
  type Begun,
  cardEditKeeping,
  cardEditKey,
  keepCardEdit,
  readCardEdit,
} from "./cardEditDraft";

/** The desktop's own words for a refusal, else the error's. */
export function wordsOf(e: unknown): string {
  if (e instanceof HyllaClientError && e.body !== undefined)
    return e.body.error;
  if (e instanceof Error && e.message !== "") return e.message;
  if (typeof e === "string" && e !== "") return e;
  return "That did not work, and the app could not say why.";
}

/** How the desktop says a card changed after the person read it. */
const STALE = "reload and try again";

/** What the person reads when another device changed the card first. */
const STALE_LEAD =
  "This card changed elsewhere, so your words were not saved. They are kept on this device.";

/** The same, while the device is still writing the words down. */
const STALE_SAVING_LEAD =
  "This card changed elsewhere, so your words were not saved. They are being kept on this device.";

/** The same, while the device cannot keep the words. */
const STALE_UNKEPT_LEAD =
  "This card changed elsewhere, so your words were not saved. They are not kept on this device, only on this page.";

/** The refusal of a stale save, with where the words stand now. */
function staleLine(cardId: string, words: string): string {
  const keeping = cardEditKeeping(cardId);
  const lead =
    keeping === "kept"
      ? STALE_LEAD
      : keeping === "saving"
        ? STALE_SAVING_LEAD
        : STALE_UNKEPT_LEAD;
  return `${lead} ${words}`;
}

/** What the dialog says when it opens on words kept from before. */
const KEPT_LEAD = "Your unsaved changes from before are shown.";

/** What the dialog says before a save would put the words over a newer card. */
const CHANGED_LEAD =
  "This card changed since you typed this. Saving puts your text in place of the new one.";

/** What the card says once its title and text are saved. */
export const SAVED_WORDS = "Saved the title and text.";

export function CardEditText({
  card,
  client,
  phone,
  onChanged,
}: {
  card: KanbanFreeCard;
  client: HyllaClient;
  phone: boolean;
  onChanged: (
    outcome: CardChangeOutcome,
    words: string,
    edit: Partial<Pick<KanbanFreeCard, "title" | "body">>,
  ) => void;
}): ReactElement {
  const id = useId();
  const [begun, setBegun] = useState<Begun | null>(null);
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [saving, setSaving] = useState(false);
  const [refused, setRefusedLine] = useState<string | null>(null);
  // The desktop's words for a stale save while that refusal is shown: its
  // line says where the typed words stand, and changes as the store answers.
  const stale = useRef<string | null>(null);
  const setRefused = (line: string | null): void => {
    stale.current = null;
    setRefusedLine(line);
  };
  // The boxes opened on words kept from before.
  const [fromKept, setFromKept] = useState(false);
  // The card version the person was told their words would go over. A save
  // sends it only while the card still has it, so no newer change is
  // written over unseen.
  const [told, setTold] = useState<string | null>(null);
  // A save was refused while this page still showed the card the words
  // began on: the person is told as the newer card arrives.
  const [owed, setOwed] = useState(false);
  if (owed && begun !== null && card.version !== begun.version) {
    setOwed(false);
    setTold(card.version);
  }
  const latest = useRef({ card, begun, title, body });
  latest.current = { card, begun, title, body };
  // Typed since the dialog opened. Words the store could not take yet are
  // held, and written once it can, by `cardEditDraft.ts`.
  const typed = useRef(false);
  const pausedAtOpen = useRef(false);
  const warned = useRef(false);
  const key = cardEditKey(card.id);

  const warnOnce = (e: unknown): void => {
    if (warned.current) return;
    warned.current = true;
    warnNotKept(e);
  };
  /** Keeps what is typed; words that match the card keep nothing. */
  const keep = (from: Begun, nextTitle: string, nextBody: string): void => {
    const now = latest.current.card;
    const same = nextTitle === now.title && nextBody === now.body;
    try {
      keepCardEdit(
        card.id,
        same ? null : { title: nextTitle, body: nextBody, begun: from },
      );
    } catch (e) {
      warnOnce(e);
    }
  };
  // A paused box keeps what it had: an edit this dialog could not show is
  // never thrown away unseen (`keepCardEdit`).
  const forget = (): void => keepCardEdit(card.id, null);
  const fromCard = (): void => {
    const now = latest.current.card;
    setBegun({ version: now.version, title: now.title, body: now.body });
    setTitle(now.title);
    setBody(now.body);
    setFromKept(false);
    setTold(null);
    setOwed(false);
  };
  const begin = (): void => {
    const now = latest.current.card;
    typed.current = false;
    pausedAtOpen.current = fieldPaused(key);
    setRefused(null);
    setOwed(false);
    const kept = readCardEdit(card.id);
    if (kept !== null && kept.title === now.title && kept.body === now.body) {
      forget();
      fromCard();
      return;
    }
    if (kept === null) {
      fromCard();
      return;
    }
    setBegun(kept.begun);
    setTitle(kept.title);
    setBody(kept.body);
    setFromKept(true);
    setTold(kept.begun.version === now.version ? null : now.version);
  };
  // A store that answers after the dialog opened: words typed meanwhile go
  // in by themselves (`cardEditDraft.ts`), which sets aside what the box
  // kept first and says a write it refuses. Untouched, or typed back to the
  // card's, the dialog shows what the store keeps: nothing of the person's
  // is lost by that, and no kept edit stays unseen under the dialog.
  useBoxChanges(key, () => {
    if (stale.current !== null) {
      setRefusedLine(staleLine(card.id, stale.current));
    }
    const shown = latest.current;
    if (shown.begun === null || fieldPaused(key)) return;
    const asCard =
      shown.title === shown.card.title && shown.body === shown.card.body;
    if (pausedAtOpen.current && (!typed.current || asCard)) {
      pausedAtOpen.current = false;
      begin();
    }
  });
  const change = (nextTitle: string, nextBody: string): void => {
    setTitle(nextTitle);
    setBody(nextBody);
    typed.current = true;
    if (begun !== null) keep(begun, nextTitle, nextBody);
  };
  const discard = (): void => {
    forget();
    fromCard();
    setRefused(null);
  };
  const over =
    begun !== null && told === card.version && card.version !== begun.version;

  const save = async (): Promise<void> => {
    if (saving || begun === null) return;
    const next = title.trim();
    if (next === "") {
      setRefused("Give the card a title.");
      return;
    }
    // Only what the person changed from what they began on is theirs to
    // send: told the card changed, those words go over it as it is now, and
    // a field they left alone keeps what someone else wrote.
    const edit: { title?: string; body?: string } = {};
    if (next !== begun.title) edit.title = next;
    if (body !== begun.body) edit.body = body;
    if (edit.title === undefined && edit.body === undefined) {
      forget();
      setBegun(null);
      return;
    }
    setSaving(true);
    setRefused(null);
    try {
      const outcome = await client.kanbanCardEdit(
        card.id,
        over ? card.version : begun.version,
        edit,
      );
      forget();
      setBegun(null);
      const dropped = outcome.dropped_links ?? [];
      const words =
        dropped.length === 0
          ? SAVED_WORDS
          : `${SAVED_WORDS} Removed ${dropped.length === 1 ? "link" : "links"}: ${dropped.join(", ")}.`;
      onChanged(outcome, words, edit);
    } catch (e) {
      const words = wordsOf(e);
      if (words.includes(STALE)) {
        setRefused(staleLine(card.id, words));
        stale.current = words;
        const now = latest.current.card.version;
        if (now === begun.version) setOwed(true);
        else setTold(now);
      } else {
        setRefused(words);
      }
    } finally {
      setSaving(false);
    }
  };
  const size = phone ? "touch" : "sm";
  return (
    <Dialog
      open={begun !== null}
      onOpenChange={(next) => {
        if (next) begin();
        else setBegun(null);
      }}
    >
      <DialogTrigger asChild>
        <Button type="button" variant="outline" size={size}>
          Edit title and text
        </Button>
      </DialogTrigger>
      <DialogContent
        aria-labelledby={`${id}-title`}
        aria-describedby={undefined}
        className="max-h-[calc(var(--vvh,100dvh)-2rem)] overflow-y-auto"
      >
        <DialogTitle id={`${id}-title`}>Title and text</DialogTitle>
        <form
          className="flex min-w-0 flex-col gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          {fromKept && (
            <div className="flex flex-wrap items-center gap-2">
              <p className="text-body">{KEPT_LEAD}</p>
              <Button
                type="button"
                variant="outline"
                size={size}
                disabled={saving}
                onClick={discard}
              >
                Discard them
              </Button>
            </div>
          )}
          {over && (
            <div className="flex min-w-0 flex-col gap-1">
              <p className="text-body [overflow-wrap:anywhere]">
                {CHANGED_LEAD}
              </p>
              <details className="min-w-0">
                <summary className="cursor-pointer text-body">
                  Show the card now
                </summary>
                <p className="text-body font-bold [overflow-wrap:anywhere]">
                  {card.title}
                </p>
                <p className="text-body whitespace-pre-wrap [overflow-wrap:anywhere]">
                  {card.body}
                </p>
              </details>
            </div>
          )}
          <Label htmlFor={`${id}-name`}>Title</Label>
          <Input
            id={`${id}-name`}
            value={title}
            disabled={saving}
            autoComplete="off"
            onChange={(e) => change(e.target.value, body)}
            className={phone ? "h-11" : undefined}
          />
          <Label htmlFor={`${id}-text`}>Text</Label>
          <Textarea
            id={`${id}-text`}
            value={body}
            disabled={saving}
            rows={8}
            onChange={(e) => change(title, e.target.value)}
          />
          {refused !== null && (
            <p
              role="alert"
              data-tone="error"
              className="text-body text-destructive [overflow-wrap:anywhere]"
            >
              {refused}
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            <Button
              type="submit"
              size={size}
              aria-disabled={saving || undefined}
            >
              {saving ? "Saving…" : "Save"}
            </Button>
            <Button
              type="button"
              variant="outline"
              size={size}
              onClick={() => {
                forget();
                setBegun(null);
              }}
            >
              Cancel
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
