/**
 * The person makes a board card: a title, the column it
 * starts in, its Details, and any files, in the one composer the answer and
 * comment boxes use. Shown in the board's own place, as an open card is,
 * with the same way back.
 *
 * What is typed is kept on the device until the card is saved, so leaving
 * the screen or a dropped link loses nothing.
 */

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useBack } from "@/lib/back";
import { fieldDraftKey, useFieldDraft } from "@/lib/fieldDraft";
import type {
  HyllaClient,
  KanbanColumn,
  NotHeld,
  SavedAttachment,
} from "@/lib/hylla";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useTap } from "@/modules/terminal/lib/useTap";
import { type ReactElement, useEffect, useId, useRef, useState } from "react";
import { columnLabel } from "./board";
import {
  COMPOSER_MAX_LINES,
  Composer,
  type SendFailure,
  SendRefused,
  sendFailure,
} from "./Composer";
import { HELD_SEND } from "./heldSend";
import { useKeptLinks } from "./keptLinks";
import { useKeptTo } from "./keptRecipients";
import { linksInText } from "./LinkPicker";
import {
  type Aliases,
  currentName,
  defaultRecipients,
  recipientChoices,
} from "./recipients";
import { useSendKeys } from "./sendKeys";

/** The surface a new card's kept text is named under. */
const NEW_CARD_SURFACE = "board-new-card";
/** Where the new card's recipients are kept, beside its title and details. */
const NEW_CARD_TO = fieldDraftKey(NEW_CARD_SURFACE, "to");
/** Where its details are kept, and the links picked into them beside. */
const NEW_CARD_DETAILS = fieldDraftKey(NEW_CARD_SURFACE, "details");

const NO_NAMES: readonly string[] = [];
const NO_ALIASES: Aliases = {};

/** The heading level a card's Details sit under once it is made. */
const TITLE_LEVEL = 2;

/** Whether `name` is a declared column others see, not the person's alone. */
function publicColumn(
  declared: readonly KanbanColumn[],
  name: string,
): boolean {
  return declared.some((c) => c.name === name && c.private !== true);
}

/** The declared columns in declared order. */
function ordered(columns: readonly KanbanColumn[]): KanbanColumn[] {
  return [...columns].sort((a, b) => a.position - b.position);
}

/**
 * @param columns the board's declared columns; the card starts in the first
 *   unless the person picks another
 * @param onClose the person went back to the board
 * @param onCreated the card was saved; receives its title, its id, and what
 *   the core told of the names it reached that nobody holds, when it told
 *   something
 */
export function NewCardPanel({
  client,
  columns,
  onClose,
  onCreated,
  person = null,
  recipientsDefault = NO_NAMES,
  participants = NO_NAMES,
  aliases = NO_ALIASES,
}: {
  client: HyllaClient;
  columns: readonly KanbanColumn[];
  onClose: () => void;
  onCreated: (title: string, cardId: string, told: NotHeld | undefined) => void;
  /** Who the desktop writes the card as; `null` where it names no one. */
  person?: string | null;
  /** Who the card goes to unless the person picks otherwise. */
  recipientsDefault?: readonly string[];
  /**
   * Who the board offers, as the core decides: each session an agent holds
   * now or whose lock cannot be read, the person and each default not proven
   * ended.
   */
  participants?: readonly string[];
  /** Older names and the current name each means. */
  aliases?: Aliases;
}): ReactElement {
  const headingId = useId();
  const titleId = useId();
  const columnId = useId();
  const draftHintId = useId();
  const declared = ordered(columns);
  const [title, setTitle, titleSent] = useFieldDraft(
    fieldDraftKey(NEW_CARD_SURFACE, "title"),
  );
  const [details, setDetails, detailsSent] = useFieldDraft(NEW_CARD_DETAILS);
  const [column, setColumn] = useState(declared[0]?.name ?? "");
  const [files, setFiles] = useState<SavedAttachment[]>([]);
  const [links, setLinks] = useKeptLinks(NEW_CARD_DETAILS);
  const names = { defaults: recipientsDefault, participants, aliases };
  // Anyone the board offers may be picked; only the defaults start picked.
  const choices = recipientChoices(names, person);
  // Kept with the title and details, so a kept card goes to whom was picked,
  // each by the name it goes by now. Unknown while the drafts are shut: the
  // defaults show, and none is kept.
  const [kept, keepTo, toSent] = useKeptTo(NEW_CARD_TO);
  // Whether the person changed the To row: added, removed or put back a
  // name, or emptied it. Until then the row shows the defaults the board
  // offers, and the core, not the screen, says whom the card reaches.
  const picked = kept !== null && kept !== undefined;
  const to = picked
    ? [...new Set(kept.names.map((n) => currentName(n, names)))]
    : defaultRecipients(names, person);
  const setTo = (names: string[]): void => keepTo({ names, seen: null });
  const keys = useSendKeys();
  const [sending, setSending] = useState(false);
  const [failure, setFailure] = useState<SendFailure | null>(null);
  const inFlight = useRef(false);
  const titleBox = useRef<HTMLInputElement | null>(null);
  useBack(onClose);

  // Where the person starts: the title. Not on the phone, where focus raises
  // the keyboard over the form before it has been seen.
  useEffect(() => {
    if (!isPhoneBuild()) titleBox.current?.focus();
  }, []);

  // Where Save draft puts a card: the board's first column that is the
  // person's alone. A board with none has no drafts, so offers no Save draft.
  const draftColumn = declared.find((c) => c.private === true)?.name ?? null;
  const sendable = title.trim() !== "" && column !== "" && !sending;
  // A draft goes to no one until it is sent, so it needs no one picked.
  const saveable = title.trim() !== "" && draftColumn !== null && !sending;
  // `send` refuses a press it cannot act on: a blank title, or a card
  // already on its way.
  const saveTap = useTap(() => {
    if (draftColumn !== null) void send(draftColumn);
  });
  const send = async (into: string = column): Promise<void> => {
    if (inFlight.current || title.trim() === "" || into === "") return;
    inFlight.current = true;
    setSending(true);
    setFailure(null);
    const sentTitle = title.trim();
    const attachments = files.map((f) => f.path);
    const sentLinks = linksInText(details, links);
    // No one picked, into a column others see: the card leaves `to` out, so
    // the core sends to the declared defaults and says which it left out
    // because they are not running now. A card into a column that is the
    // person's alone goes with the names shown, as a draft always has.
    const sentTo = picked || !publicColumn(declared, into) ? { to } : {};
    // Only an answer from the core can say it; a send found saved has none.
    let told: NotHeld | undefined;
    try {
      const cardId = await keys.send(
        {
          title: sentTitle,
          column: into,
          text: details,
          to,
          files: attachments,
          links: sentLinks,
        },
        async (key) => {
          const outcome = await client.kanbanCardCreate({
            key,
            title: sentTitle,
            body: details,
            column: into,
            ...sentTo,
            attachments,
            links: sentLinks,
          });
          told = outcome.not_held;
          return outcome.card_id;
        },
      );
      titleSent();
      detailsSent();
      setLinks([]);
      toSent();
      onCreated(sentTitle, cardId, told);
    } catch (err) {
      setFailure(sendFailure(err));
    } finally {
      inFlight.current = false;
      setSending(false);
    }
  };

  const fields = (
    <>
      <Label htmlFor={titleId}>Title</Label>
      <Input
        id={titleId}
        ref={titleBox}
        value={title}
        onChange={(e) => setTitle(e.target.value)}
        onKeyDown={(e) => {
          // One line: Enter moves on rather than sending half a card.
          if (e.key === "Enter") e.preventDefault();
        }}
        disabled={sending}
        autoComplete="off"
        className={isPhoneBuild() ? "h-11" : undefined}
      />
      <Label htmlFor={columnId}>Column</Label>
      <Select value={column} onValueChange={setColumn} disabled={sending}>
        <SelectTrigger
          id={columnId}
          className={`w-full @min-[40rem]:w-80 ${isPhoneBuild() ? "h-11" : ""}`}
          data-testid="kanban-new-card-column"
        >
          <SelectValue placeholder="Pick a column" />
        </SelectTrigger>
        <SelectContent>
          {declared.map((c) => (
            <SelectItem key={c.name} value={c.name}>
              {columnLabel(columns, c.name)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </>
  );

  return (
    <section
      aria-labelledby={headingId}
      data-testid="kanban-new-card"
      // Gives way to the form as an open card does (`phoneInputs.css`).
      data-new-card-panel=""
      data-readable=""
      // A reading width at most, centred: a form as wide as an iPad is hard
      // to read across.
      className="relative mx-auto flex min-h-0 w-full max-w-3xl flex-1 flex-col rounded-lg border bg-card text-body text-card-foreground"
      onKeyDown={(e) => {
        // A menu or dialog opened here handles its own Escape first.
        if (e.key !== "Escape" || e.defaultPrevented) return;
        e.preventDefault();
        onClose();
      }}
    >
      {/* One pane scrolls, heading and form together: with the keyboard up
          the panel is short, and a heading fixed above a second scroller
          took the room the fields needed. A field typed in is brought above
          the keyboard by scrolling this pane (`viewport.ts`). */}
      <div
        data-new-card-body=""
        className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-4"
      >
        {/* Back is the board header's arrow, above it. */}
        <h2 id={headingId} className="text-panel text-foreground">
          New card
        </h2>
        {declared.length === 0 && (
          <p role="alert" data-tone="error" className="text-destructive">
            This board declares no columns, so a card has nowhere to go.
          </p>
        )}
        <Composer
          client={client}
          testId="kanban-new-card-form"
          sendKey={keys.filesKey}
          fields={fields}
          recipients={{ picked: to, choices, onChange: setTo }}
          label="Details"
          text={details}
          setText={setDetails}
          files={files}
          setFiles={setFiles}
          filesLabel="Files the card is made with"
          filesTestId="kanban-new-card-files"
          sending={sending}
          sendable={sendable}
          sendLabel={sending ? "Creating…" : "Create card"}
          onSend={() => void send()}
          beforeSend={
            draftColumn !== null && (
              <Button
                type="button"
                variant="outline"
                // Pressable while it cannot save, saying so, as Send is: a
                // disabled button lets a press through to what is under it.
                aria-disabled={!saveable || undefined}
                aria-describedby={draftHintId}
                onMouseDown={(e) => e.preventDefault()}
                className={HELD_SEND}
                {...saveTap}
              >
                Save draft
              </Button>
            )
          }
          previewOf="the card's Details"
          previewUnder={TITLE_LEVEL}
          maxLines={COMPOSER_MAX_LINES * 2}
          filesInFull
          linking={{ links, setLinks, column }}
          notices={
            <>
              {draftColumn !== null && (
                <p
                  id={draftHintId}
                  className="text-small text-muted-foreground"
                >
                  Save draft keeps it in {columnLabel(columns, draftColumn)},
                  for you alone, until you send it.
                </p>
              )}
              {failure !== null && (
                <SendRefused
                  what="Card"
                  failure={failure}
                  onDismiss={() => setFailure(null)}
                />
              )}
            </>
          }
        />
      </div>
    </section>
  );
}
