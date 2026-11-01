/**
 * Changing who a card itself goes to, after it is made (DL-681 item 6). The
 * names ticked are sent as one change, `to` alone; the desktop records it
 * with a line in the card's thread naming who did it (DL-688 item 3). A name
 * added is told once, by the card; a name taken off hears nothing more.
 */

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import {
  type CardChangeOutcome,
  type HyllaClient,
  HyllaClientError,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { type ReactElement, type Ref, useId, useState } from "react";
import { namesInWords } from "./Composer";
import { type Aliases, currentName, sentTo } from "./recipients";

/** The desktop's own words for a refusal, else the error's. */
function wordsOf(e: unknown): string {
  if (e instanceof HyllaClientError && e.body !== undefined)
    return e.body.error;
  if (e instanceof Error && e.message !== "") return e.message;
  if (typeof e === "string" && e !== "") return e;
  return "That did not work, and the app could not say why.";
}

/** What the card says once its recipients changed. */
function changedWords(to: readonly string[]): string {
  return to.length === 0
    ? "Now goes to no one."
    : `Now goes to ${namesInWords(to)}.`;
}

export function CardRecipients({
  card,
  choices,
  aliases,
  client,
  phone,
  onChanged,
  triggerRef,
}: {
  card: KanbanFreeCard;
  /** Everyone who may be picked, as the composers offer them. */
  choices: readonly string[];
  aliases: Aliases;
  client: HyllaClient;
  phone: boolean;
  triggerRef?: Ref<HTMLButtonElement>;
  onChanged: (
    outcome: CardChangeOutcome,
    words: string,
    edit: Pick<KanbanFreeCard, "to">,
  ) => void;
}): ReactElement {
  const id = useId();
  const now = sentTo(card, aliases);
  // A remote read must not turn an unsaved pick into an overwrite on a new base.
  const [begun, setBegun] = useState<{
    version: string;
    to: readonly string[];
  } | null>(null);
  const [draft, setDraft] = useState<string[]>(now);
  const [saving, setSaving] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  // Every name offered, and any the card goes to that is offered no more;
  // never who made it, by any name: a card never reaches its maker, and the
  // desktop refuses that name.
  const maker = currentName(card.author, { aliases });
  const offered = [
    ...choices.map((n) => currentName(n, { aliases })),
    ...now,
    ...(begun?.to ?? []),
    ...draft,
  ].filter((n, i, all) => n !== maker && all.indexOf(n) === i);
  const begin = (): void => {
    setDraft(now);
    setRefused(null);
    setBegun({ version: card.version, to: now });
  };
  const save = async (): Promise<void> => {
    if (saving || begun === null) return;
    const same =
      draft.length === begun.to.length &&
      draft.every((n) => begun.to.includes(n));
    if (same) {
      setBegun(null);
      return;
    }
    setSaving(true);
    setRefused(null);
    try {
      const outcome = await client.kanbanCardEdit(card.id, begun.version, {
        to: draft,
      });
      setBegun(null);
      onChanged(outcome, changedWords(draft), { to: draft });
    } catch (e) {
      setRefused(wordsOf(e));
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
        <Button ref={triggerRef} type="button" variant="outline" size={size}>
          Change who gets this card
        </Button>
      </DialogTrigger>
      <DialogContent
        aria-labelledby={`${id}-title`}
        aria-describedby={undefined}
        className="max-h-[calc(var(--vvh,100dvh)-2rem)] overflow-y-auto"
      >
        <DialogTitle id={`${id}-title`}>Who gets this card</DialogTitle>
        <fieldset
          aria-labelledby={`${id}-title`}
          className="m-0 flex min-w-0 flex-col gap-2 rounded-2xl border p-3"
        >
          <p className="text-small text-muted-foreground">
            A name added is told once, and can read the whole thread. A name
            taken off hears nothing more.
          </p>
          <ul className="flex flex-col gap-1">
            {offered.map((name) => (
              <li key={name}>
                <label
                  className={`flex cursor-pointer items-center gap-2 text-body ${phone ? "min-h-11" : "min-h-8"}`}
                >
                  <input
                    type="checkbox"
                    checked={draft.includes(name)}
                    disabled={saving}
                    onChange={(e) =>
                      setDraft((was) =>
                        e.target.checked
                          ? [...was.filter((n) => n !== name), name]
                          : was.filter((n) => n !== name),
                      )
                    }
                    className="size-4 accent-primary"
                  />
                  <span className="min-w-0 [overflow-wrap:anywhere]">
                    {name}
                  </span>
                </label>
              </li>
            ))}
          </ul>
          {refused !== null && (
            <p
              role="alert"
              data-tone="error"
              className="text-body text-destructive"
            >
              {refused}
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            <Button
              type="button"
              size={size}
              aria-disabled={saving || undefined}
              onClick={() => void save()}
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
        </fieldset>
      </DialogContent>
    </Dialog>
  );
}
