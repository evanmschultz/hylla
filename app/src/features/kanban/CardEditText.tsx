/**
 * The person goes on writing a card they made, a draft above all, from any
 * device: its title and text change as one edit, sent with the version the
 * person had when they began, so a change another device made meanwhile is
 * refused, never written over (DL-635 item 6). What they typed stays in the
 * dialog until they save it or cancel. Only who made a card may change its
 * words; the desktop refuses anyone else, and this offers no one else.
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
import {
  type CardChangeOutcome,
  type HyllaClient,
  HyllaClientError,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { type ReactElement, useId, useState } from "react";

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
  "This card changed on the other device, so your words were not saved. They are still here: copy them, then Cancel and open it again to see the new version.";

/** What the card says once its title and text are saved. */
export const SAVED_WORDS = "Saved the title and text.";

interface Begun {
  /** The version the person began from: a save is checked against it. */
  version: string;
  title: string;
  body: string;
}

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
  const [refused, setRefused] = useState<string | null>(null);
  const begin = (): void => {
    setBegun({ version: card.version, title: card.title, body: card.body });
    setTitle(card.title);
    setBody(card.body);
    setRefused(null);
  };
  const save = async (): Promise<void> => {
    if (saving || begun === null) return;
    const next = title.trim();
    if (next === "") {
      setRefused("Give the card a title.");
      return;
    }
    const edit: { title?: string; body?: string } = {};
    if (next !== begun.title) edit.title = next;
    if (body !== begun.body) edit.body = body;
    if (edit.title === undefined && edit.body === undefined) {
      setBegun(null);
      return;
    }
    setSaving(true);
    setRefused(null);
    try {
      const outcome = await client.kanbanCardEdit(card.id, begun.version, edit);
      setBegun(null);
      onChanged(outcome, SAVED_WORDS, edit);
    } catch (e) {
      const words = wordsOf(e);
      setRefused(words.includes(STALE) ? `${STALE_LEAD} ${words}` : words);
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
          <Label htmlFor={`${id}-name`}>Title</Label>
          <Input
            id={`${id}-name`}
            value={title}
            disabled={saving}
            autoComplete="off"
            onChange={(e) => setTitle(e.target.value)}
            className={phone ? "h-11" : undefined}
          />
          <Label htmlFor={`${id}-text`}>Text</Label>
          <Textarea
            id={`${id}-text`}
            value={body}
            disabled={saving}
            rows={8}
            onChange={(e) => setBody(e.target.value)}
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
              onClick={() => setBegun(null)}
            >
              Cancel
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
