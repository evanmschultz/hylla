/**
 * The person makes a board card (DL-540 item 3): a title, the column it
 * starts in, its Details, and any files, in the one composer the answer and
 * comment boxes use. Shown in the board's own place, as an open card is
 * (DL-460), with the same way back.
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
import type { HyllaClient, KanbanColumn, SavedAttachment } from "@/lib/hylla";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { ArrowLeft01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { type ReactElement, useEffect, useId, useRef, useState } from "react";
import { columnLabel } from "./board";
import {
  COMPOSER_MAX_LINES,
  Composer,
  newKey,
  type SendFailure,
  SendRefused,
  sendFailure,
} from "./Composer";
import { BACK_TO_BOARD } from "./KanbanCardDetail";
import { keepRecipients, readKeptRecipients } from "./keptRecipients";
import { defaultRecipients } from "./recipients";

/** The surface a new card's kept text is named under. */
const NEW_CARD_SURFACE = "board-new-card";
/** Where the new card's recipients are kept, beside its title and details. */
const NEW_CARD_TO = fieldDraftKey(NEW_CARD_SURFACE, "to");

/** The heading level a card's Details sit under once it is made. */
const TITLE_LEVEL = 2;

/** The declared columns in declared order. */
function ordered(columns: readonly KanbanColumn[]): KanbanColumn[] {
  return [...columns].sort((a, b) => a.position - b.position);
}

/**
 * @param columns the board's declared columns; the card starts in the first
 *   unless the person picks another
 * @param onClose the person went back to the board
 * @param onCreated the card was saved; receives its title
 */
export function NewCardPanel({
  client,
  columns,
  onClose,
  onCreated,
  person = null,
  recipientsDefault = [],
}: {
  client: HyllaClient;
  columns: readonly KanbanColumn[];
  onClose: () => void;
  onCreated: (title: string, cardId: string) => void;
  /** Who the desktop writes the card as; `null` where it names no one. */
  person?: string | null;
  /**
   * Who the card goes to unless the person picks otherwise, and all a new
   * card may be sent to: it has no writers yet.
   */
  recipientsDefault?: readonly string[];
}): ReactElement {
  const headingId = useId();
  const titleId = useId();
  const columnId = useId();
  const declared = ordered(columns);
  const [title, setTitle, titleSent] = useFieldDraft(
    fieldDraftKey(NEW_CARD_SURFACE, "title"),
  );
  const [details, setDetails, detailsSent] = useFieldDraft(
    fieldDraftKey(NEW_CARD_SURFACE, "details"),
  );
  const [column, setColumn] = useState(declared[0]?.name ?? "");
  const [files, setFiles] = useState<SavedAttachment[]>([]);
  const choices = defaultRecipients(recipientsDefault, person);
  // Kept with the title and details, so a kept card goes to whom was picked.
  const [to, setToShown] = useState<string[]>(
    () => readKeptRecipients(NEW_CARD_TO) ?? choices,
  );
  const setTo = (names: string[]): void => {
    keepRecipients(NEW_CARD_TO, names);
    setToShown(names);
  };
  // Kept until the card is saved, so sending again never makes two.
  const [key] = useState(newKey);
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

  const sendable = title.trim() !== "" && column !== "" && !sending;
  const send = async (): Promise<void> => {
    if (inFlight.current || !sendable || to.length === 0) return;
    inFlight.current = true;
    setSending(true);
    setFailure(null);
    try {
      const made = await client.kanbanCardCreate({
        key,
        title: title.trim(),
        body: details,
        column,
        to,
        attachments: files.map((f) => f.path),
      });
      titleSent();
      detailsSent();
      keepRecipients(NEW_CARD_TO, null);
      onCreated(title.trim(), made.card_id);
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
      className="relative flex min-h-0 flex-1 flex-col rounded-lg border bg-card text-sm text-card-foreground"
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
        <div>
          <Button
            variant="outline"
            size={isPhoneBuild() ? "touch" : "default"}
            onClick={onClose}
            data-testid="kanban-new-card-back"
          >
            <HugeiconsIcon icon={ArrowLeft01Icon} aria-hidden="true" />
            {BACK_TO_BOARD}
          </Button>
        </div>
        <h2 id={headingId} className="text-lg font-medium text-foreground">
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
          previewOf="the card's Details"
          previewUnder={TITLE_LEVEL}
          maxLines={COMPOSER_MAX_LINES * 2}
          filesInFull
          notices={
            failure !== null && (
              <SendRefused
                what="Card"
                failure={failure}
                onDismiss={() => setFailure(null)}
              />
            )
          }
        />
      </div>
    </section>
  );
}
