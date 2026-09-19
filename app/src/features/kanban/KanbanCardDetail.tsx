/**
 * One card's thread in a side panel: its comments, its questions with the
 * answers that settle them, its outcomes, and an answer box on each open
 * question. Answering resumes the run waiting at the card's gate, so the call
 * holds until that run stops; the board then re-reads the work graph.
 *
 * ERROR SURFACE (HYLLA.md §9): a refused answer renders `[role="alert"]
 * [data-tone="error"]` with the server's message and keeps the typed text, so
 * the developer can read why and retry.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { Textarea } from "@/components/ui/textarea";
import type {
  CardAnswerOutcome,
  HyllaClient,
  KanbanCard,
  KanbanEntry,
  KanbanQuestion,
} from "@/lib/hylla";
import {
  type FormEvent,
  type KeyboardEvent,
  type ReactElement,
  type Ref,
  useId,
  useRef,
  useState,
} from "react";

function Entry({ entry }: { entry: KanbanEntry }): ReactElement {
  return (
    <li data-entry-id={entry.id} className="rounded-md border px-2 py-1.5">
      <p className="whitespace-pre-wrap">{entry.body}</p>
      <p className="text-xs text-muted-foreground">{entry.author}</p>
    </li>
  );
}

function Section({
  title,
  children,
}: {
  title: string;
  children: ReactElement | ReactElement[];
}): ReactElement {
  const id = useId();
  return (
    <section aria-labelledby={id} className="flex flex-col gap-2">
      <h3 id={id} className="text-sm font-medium">
        {title}
      </h3>
      {children}
    </section>
  );
}

type AnswerState =
  | { kind: "idle" }
  | { kind: "sending" }
  | { kind: "failed"; message: string }
  | { kind: "answered"; outcome: CardAnswerOutcome };

/** The answer box for one open question. */
function AnswerForm({
  card,
  question,
  client,
  onAnswered,
  boxRef,
}: {
  card: KanbanCard;
  question: KanbanQuestion;
  client: HyllaClient;
  onAnswered: () => void;
  boxRef?: Ref<HTMLTextAreaElement>;
}): ReactElement {
  const boxId = useId();
  const [text, setText] = useState("");
  const [state, setState] = useState<AnswerState>({ kind: "idle" });
  const sending = state.kind === "sending";
  // The server refuses a blank answer too; refusing here spares the round trip.
  const sendable = text.trim() !== "" && !sending;

  const submit = async (): Promise<void> => {
    if (!sendable) return;
    setState({ kind: "sending" });
    try {
      const outcome = await client.kanbanCardAnswer(
        card.id,
        question.id,
        text,
      );
      setState({ kind: "answered", outcome });
      onAnswered();
    } catch (err) {
      setState({
        kind: "failed",
        message: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const onSubmit = (e: FormEvent): void => {
    e.preventDefault();
    void submit();
  };

  // Plain Enter keeps its newline; the modifier chord is the keyboard submit.
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>): void => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void submit();
    }
  };

  if (state.kind === "answered") {
    return (
      <p role="status" className="text-xs text-muted-foreground">
        Answered — run {state.outcome.run_id} {state.outcome.run_status}.
      </p>
    );
  }

  return (
    <form onSubmit={onSubmit} className="flex flex-col gap-2">
      <Label htmlFor={boxId}>Answer: {question.body}</Label>
      <Textarea
        id={boxId}
        ref={boxRef}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
        disabled={sending}
        aria-describedby={`${boxId}-hint`}
      />
      <p id={`${boxId}-hint`} className="text-xs text-muted-foreground">
        Ctrl+Enter or ⌘+Enter sends.
      </p>
      {state.kind === "failed" && (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Answer refused</AlertTitle>
          <AlertDescription>{state.message}</AlertDescription>
        </Alert>
      )}
      <Button type="submit" size="sm" disabled={!sendable}>
        {sending ? "Sending…" : "Send answer"}
      </Button>
    </form>
  );
}

function QuestionItem({
  card,
  question,
  client,
  onAnswered,
  boxRef,
}: {
  card: KanbanCard;
  question: KanbanQuestion;
  client: HyllaClient;
  onAnswered: () => void;
  boxRef?: Ref<HTMLTextAreaElement>;
}): ReactElement {
  const open =question.answers.length === 0;
  return (
    <li
      data-question-id={question.id}
      data-question-open={open}
      className="flex flex-col gap-2 rounded-md border px-2 py-1.5"
    >
      <p className="whitespace-pre-wrap">{question.body}</p>
      <p className="text-xs text-muted-foreground">
        {question.author} · {open ? "open" : "answered"}
      </p>
      {open ? (
        <AnswerForm
          card={card}
          question={question}
          client={client}
          onAnswered={onAnswered}
          boxRef={boxRef}
        />
      ) : (
        <ul className="flex flex-col gap-1 pl-3">
          {question.answers.map((a) => (
            <Entry key={a.id} entry={a} />
          ))}
        </ul>
      )}
    </li>
  );
}

/**
 * @param card the card shown; `null` closes the panel
 * @param onClose the developer dismissed the panel (Esc, overlay, close button)
 * @param onAnswered an answer was accepted, so the board is stale
 * @param onCloseAutoFocus where focus goes on close; defaults to Radix's own
 */
export function KanbanCardDetail({
  card,
  client,
  onClose,
  onAnswered,
  onCloseAutoFocus,
}: {
  card: KanbanCard | null;
  client: HyllaClient;
  onClose: () => void;
  onAnswered: () => void;
  onCloseAutoFocus?: (e: Event) => void;
}): ReactElement {
  const firstBox = useRef<HTMLTextAreaElement>(null);
  const firstOpen = card?.questions.find((q) => q.answers.length === 0);
  return (
    <Sheet open={card !== null} onOpenChange={(open) => !open && onClose()}>
      {card !== null && (
        <SheetContent
          data-testid="kanban-card-detail"
          data-card-id={card.id}
          className="overflow-y-auto"
          onOpenAutoFocus={(e) => {
            // An open question is why the developer is here: land on its box.
            if (firstBox.current !== null) {
              e.preventDefault();
              firstBox.current.focus();
            }
          }}
          onCloseAutoFocus={onCloseAutoFocus}
        >
          <SheetHeader>
            <SheetTitle>{card.step_key}</SheetTitle>
            <SheetDescription>
              Run {card.run_id} · {card.column}
            </SheetDescription>
          </SheetHeader>
          <div className="flex flex-col gap-4 px-6 pb-6">
            <Section title={`Questions (${card.questions.length})`}>
              {card.questions.length === 0 ? (
                <p className="text-muted-foreground">No questions.</p>
              ) : (
                <ul className="flex flex-col gap-2">
                  {card.questions.map((q) => (
                    <QuestionItem
                      key={q.id}
                      card={card}
                      question={q}
                      client={client}
                      onAnswered={onAnswered}
                      boxRef={q === firstOpen ? firstBox : undefined}
                    />
                  ))}
                </ul>
              )}
            </Section>
            <Section title={`Comments (${card.comments.length})`}>
              {card.comments.length === 0 ? (
                <p className="text-muted-foreground">No comments.</p>
              ) : (
                <ul className="flex flex-col gap-2">
                  {card.comments.map((c) => (
                    <Entry key={c.id} entry={c} />
                  ))}
                </ul>
              )}
            </Section>
            <Section title={`Outcome (${card.outcomes.length})`}>
              {card.outcomes.length === 0 ? (
                <p className="text-muted-foreground">No outcome yet.</p>
              ) : (
                <ul className="flex flex-col gap-2">
                  {card.outcomes.map((o) => (
                    <Entry key={o.id} entry={o} />
                  ))}
                </ul>
              )}
            </Section>
          </div>
        </SheetContent>
      )}
    </Sheet>
  );
}
