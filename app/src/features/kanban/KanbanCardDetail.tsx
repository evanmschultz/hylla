/**
 * One card's thread in a side panel: its questions with the answers that settle
 * them, its comments and outcomes, and an answer box on each open question. A
 * board card can also be deleted from here, after one confirming question.
 *
 * Two card shapes share it. A run's step card is headed by its step key, and an
 * answer resumes the run waiting at its gate, so the call holds until that run
 * stops. A board card is tied to no run: it is headed by its title, and an
 * answer is only recorded. Either way the board then re-reads the work graph.
 *
 * Each question leads with one line; the full text is on request, so a long
 * question never lands on the reader first (HYLLA.md Rule Zero).
 *
 * ERROR SURFACE (HYLLA.md §9): a refused answer renders `[role="alert"]
 * [data-tone="error"]` with the server's message and keeps the typed text, so
 * the developer can read why and retry.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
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
  KanbanFreeCard,
  KanbanQuestion,
} from "@/lib/hylla";
import { Delete02Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type FormEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  type Ref,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import { isBoardCard, questionText } from "./board";

/** Either card the board shows. */
export type DetailCard = KanbanCard | KanbanFreeCard;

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
  children: ReactNode;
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

/** Text shown only when asked for; native, so keyboard and screen readers get it free. */
function More({
  summary,
  children,
}: {
  summary: string;
  children: ReactNode;
}): ReactElement {
  return (
    <details className="group rounded-md">
      <summary className="cursor-pointer rounded-sm text-sm text-primary underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-ring">
        {summary}
      </summary>
      <div className="mt-1 whitespace-pre-wrap">{children}</div>
    </details>
  );
}

/** What the panel says once an answer is accepted. */
export function answeredMessage(outcome: CardAnswerOutcome): string {
  if (outcome.run_id === null) return "Answer saved.";
  return `Answer sent. Run ${outcome.run_status ?? "status unknown"}.`;
}

/**
 * The server's own reason out of a transport error. The client reports
 * `<status> <path>: <body>`, and a JSON `error` body is the sentence worth
 * reading; anything else is shown whole rather than guessed at.
 */
export function refusalReason(message: string): string {
  const body = /^\d{3} \S+: (\{.*\})$/s.exec(message)?.[1];
  if (body === undefined) return message;
  try {
    const parsed: unknown = JSON.parse(body);
    if (
      typeof parsed === "object" &&
      parsed !== null &&
      "error" in parsed &&
      typeof parsed.error === "string"
    )
      return parsed.error;
  } catch {
    // Not JSON after all: the whole message is the most honest thing to show.
  }
  return message;
}

type AnswerState =
  | { kind: "idle" }
  | { kind: "sending" }
  | { kind: "failed"; message: string }
  | { kind: "answered" };

/** The answer box for one open question. */
function AnswerForm({
  cardId,
  question,
  headline,
  client,
  onAnswered,
  boxRef,
}: {
  cardId: string;
  question: KanbanQuestion;
  headline: string;
  client: HyllaClient;
  onAnswered: (outcome: CardAnswerOutcome) => void;
  boxRef?: Ref<HTMLTextAreaElement>;
}): ReactElement | null {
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
      const outcome = await client.kanbanCardAnswer(cardId, question.id, text);
      setState({ kind: "answered" });
      onAnswered(outcome);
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

  // The panel announces the outcome; the question re-renders answered on the next read.
  if (state.kind === "answered") return null;

  return (
    <form onSubmit={onSubmit} className="flex flex-col gap-2">
      <Label htmlFor={boxId}>Your answer</Label>
      <Textarea
        id={boxId}
        ref={boxRef}
        aria-label={`Your answer to: ${headline}`}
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
          <AlertDescription>{refusalReason(state.message)}</AlertDescription>
        </Alert>
      )}
      <Button type="submit" disabled={!sendable} className="self-start">
        {sending ? "Sending…" : "Send answer"}
      </Button>
    </form>
  );
}

/** A DOM id for a question, unique within the panel and safe in a fragment. */
function questionDomId(index: number): string {
  return `kanban-question-${index}`;
}

/** Moves focus to the question a follow-up replies to; focusing scrolls the
 * panel's own scroller, which a fragment jump would not reliably do. */
function jumpTo(e: MouseEvent<HTMLAnchorElement>, domId: string): void {
  const target = document.getElementById(domId);
  if (target === null) return;
  e.preventDefault();
  target.focus();
}

/**
 * Moves focus to the question a tapped push named — its answer box when it is
 * open — and brings it into view. `false` when the panel does not hold it.
 */
function focusLinkedQuestion(questionId: string): boolean {
  const panel = document.querySelector('[data-testid="kanban-card-detail"]');
  const item = [
    ...(panel?.querySelectorAll<HTMLElement>("[data-question-id]") ?? []),
  ].find((el) => el.dataset.questionId === questionId);
  if (item === undefined) return false;
  (item.querySelector<HTMLElement>("textarea") ?? item).focus();
  item.scrollIntoView?.({ block: "center" });
  return true;
}

function QuestionItem({
  cardId,
  question,
  index,
  questions,
  client,
  onAnswered,
  boxRef,
  linked,
}: {
  cardId: string;
  question: KanbanQuestion;
  index: number;
  questions: KanbanQuestion[];
  client: HyllaClient;
  onAnswered: (outcome: CardAnswerOutcome) => void;
  boxRef?: Ref<HTMLTextAreaElement>;
  /** The question a tapped push opened. */
  linked: boolean;
}): ReactElement {
  const open = question.answers.length === 0;
  const { headline, detail } = questionText(question);
  const headingId = useId();
  const priorIndex =
    question.caused_by === null
      ? -1
      : questions.findIndex((q) => q.id === question.caused_by);
  return (
    <li
      id={questionDomId(index)}
      tabIndex={-1}
      aria-labelledby={headingId}
      data-question-id={question.id}
      data-question-open={open}
      data-question-linked={linked || undefined}
      className={`flex flex-col gap-2 rounded-md border px-3 py-2 focus-visible:outline-2 focus-visible:outline-ring ${
        linked ? "border-primary" : ""
      }`}
    >
      <h4 id={headingId} className="text-base font-medium break-words">
        {headline}
      </h4>
      <p className="text-xs text-muted-foreground">
        {open ? "Open" : "Answered"} · asked by {question.author}
      </p>
      {question.caused_by !== null && (
        <p className="text-sm" data-follows-up={question.caused_by}>
          {priorIndex === -1 ? (
            "Follows up a question on another card."
          ) : (
            <>
              Follows up:{" "}
              <a
                href={`#${questionDomId(priorIndex)}`}
                onClick={(e) => jumpTo(e, questionDomId(priorIndex))}
                className="rounded-sm text-primary underline underline-offset-2 focus-visible:outline-2 focus-visible:outline-ring"
              >
                {questionText(questions[priorIndex]).headline}
              </a>
            </>
          )}
        </p>
      )}
      {detail !== null && <More summary="Show full question">{detail}</More>}
      {open ? (
        <AnswerForm
          cardId={cardId}
          question={question}
          headline={headline}
          client={client}
          onAnswered={onAnswered}
          boxRef={boxRef}
        />
      ) : (
        <ul aria-label="Answer" className="flex flex-col gap-1">
          {question.answers.map((a) => (
            <Entry key={a.id} entry={a} />
          ))}
        </ul>
      )}
    </li>
  );
}

function Entries({
  title,
  entries,
  empty,
}: {
  title: string;
  entries: KanbanEntry[];
  empty: string | null;
}): ReactElement | null {
  if (entries.length === 0 && empty === null) return null;
  return (
    <Section title={`${title} (${entries.length})`}>
      {entries.length === 0 ? (
        <p className="text-muted-foreground">{empty}</p>
      ) : (
        <ul className="flex flex-col gap-2">
          {entries.map((e) => (
            <Entry key={e.id} entry={e} />
          ))}
        </ul>
      )}
    </Section>
  );
}

type DeleteState =
  | { kind: "idle" }
  | { kind: "deleting" }
  | { kind: "failed"; message: string };

/** Every thread node a delete takes: questions, their answers, comments, outcomes. */
export function threadIds(card: KanbanFreeCard): string[] {
  return [
    ...card.questions.flatMap((q) => [q.id, ...q.answers.map((a) => a.id)]),
    ...card.comments.map((c) => c.id),
    ...card.outcomes.map((o) => o.id),
  ];
}

function counted(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** One plain line saying what a delete takes with the card. */
export function threadSummary(card: KanbanFreeCard): string {
  const open = card.questions.filter((q) => q.answers.length === 0).length;
  const parts: string[] = [];
  if (card.questions.length > 0) {
    const questions = counted(card.questions.length, "question", "questions");
    parts.push(open > 0 ? `${questions} (${open} still open)` : questions);
  }
  if (card.comments.length > 0) {
    parts.push(counted(card.comments.length, "comment", "comments"));
  }
  if (card.outcomes.length > 0) {
    parts.push(counted(card.outcomes.length, "outcome", "outcomes"));
  }
  if (parts.length === 0) return "Nothing else is attached to it.";
  const list =
    parts.length === 1
      ? parts[0]
      : `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
  const one =
    parts.length === 1 &&
    card.questions.length + card.comments.length + card.outcomes.length === 1;
  return `Its ${list} ${one ? "goes" : "go"} with it.`;
}

/**
 * Deletes a board card after one plain question. Cancel holds focus, so Enter
 * alone never deletes; a refusal stays in the panel with the server's reason.
 * The question is asked about the card as it stood when the dialog opened, and
 * the delete names that card version and thread, so a change to either since
 * refuses it rather than going unseen.
 */
function DeleteCard({
  card,
  client,
  onDeleted,
}: {
  card: KanbanFreeCard;
  client: HyllaClient;
  onDeleted: (title: string) => void;
}): ReactElement {
  const [state, setState] = useState<DeleteState>({ kind: "idle" });
  const [asked, setAsked] = useState<KanbanFreeCard | null>(null);
  const deleting = state.kind === "deleting";
  const shown = asked ?? card;

  const confirm = async (): Promise<void> => {
    setState({ kind: "deleting" });
    try {
      await client.kanbanCardDelete(shown.id, shown.version, threadIds(shown));
      setState({ kind: "idle" });
      onDeleted(shown.title);
    } catch (err) {
      setState({
        kind: "failed",
        message: err instanceof Error ? err.message : String(err),
      });
    }
  };

  return (
    <div className="flex flex-col gap-2 border-t pt-4">
      {state.kind === "failed" && (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Delete refused</AlertTitle>
          <AlertDescription>{refusalReason(state.message)}</AlertDescription>
        </Alert>
      )}
      <AlertDialog onOpenChange={(open) => setAsked(open ? card : null)}>
        <AlertDialogTrigger asChild>
          <Button
            variant="destructive"
            className="self-start"
            disabled={deleting}
          >
            <HugeiconsIcon icon={Delete02Icon} aria-hidden="true" />
            {deleting ? "Deleting…" : "Delete card"}
          </Button>
        </AlertDialogTrigger>
        <AlertDialogContent
          onOpenAutoFocus={(e) => {
            // Land on Cancel: the destructive choice must be a deliberate move.
            e.preventDefault();
            (e.currentTarget as HTMLElement)
              .querySelector<HTMLElement>("[data-delete-cancel]")
              ?.focus();
          }}
        >
          <AlertDialogHeader>
            <AlertDialogTitle className="break-words">
              Delete “{shown.title}”?
            </AlertDialogTitle>
            <AlertDialogDescription>
              This can't be undone.
              <br />
              {threadSummary(shown)}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel data-delete-cancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => void confirm()}
            >
              Delete
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

/**
 * @param card the card shown; `null` closes the panel
 * @param onClose the developer dismissed the panel (Esc, overlay, close button)
 * @param onAnswered an answer was accepted, so the board is stale
 * @param onDeleted a board card was deleted; receives its title
 * @param onCloseAutoFocus where focus goes on close; defaults to Radix's own
 * @param focusQuestionId the question a tapped push opened; focus lands on it
 */
export function KanbanCardDetail({
  card,
  client,
  onClose,
  onAnswered,
  onDeleted,
  onCloseAutoFocus,
  focusQuestionId = null,
}: {
  card: DetailCard | null;
  client: HyllaClient;
  onClose: () => void;
  onAnswered: () => void;
  onDeleted: (title: string) => void;
  onCloseAutoFocus?: (e: Event) => void;
  focusQuestionId?: string | null;
}): ReactElement {
  const firstBox = useRef<HTMLTextAreaElement>(null);
  const statusRef = useRef<HTMLParagraphElement>(null);
  // Keyed by card: a message belongs to the card it was sent from.
  const [saved, setSaved] = useState<{ cardId: string; text: string } | null>(
    null,
  );
  const firstOpen = card?.questions.find((q) => q.answers.length === 0);
  const board = card !== null && isBoardCard(card);
  const savedText =
    saved !== null && saved.cardId === card?.id ? saved.text : null;

  // A tap naming another question on the card already open: no open event
  // fires, so focus moves here.
  const cardOpen = card !== null;
  useEffect(() => {
    if (cardOpen && focusQuestionId !== null) {
      focusLinkedQuestion(focusQuestionId);
    }
  }, [cardOpen, focusQuestionId]);

  const answered = (cardId: string, outcome: CardAnswerOutcome): void => {
    setSaved({ cardId, text: answeredMessage(outcome) });
    // The answer box just left the page; keep focus where the result is said.
    statusRef.current?.focus();
    onAnswered();
  };

  return (
    <Sheet open={card !== null} onOpenChange={(open) => !open && onClose()}>
      {card !== null && (
        <SheetContent
          data-testid="kanban-card-detail"
          data-card-id={card.id}
          data-card-kind={board ? "board" : "step"}
          className="overflow-y-auto data-[side=right]:w-full data-[side=right]:sm:max-w-md"
          onOpenAutoFocus={(e) => {
            // A tapped push named one question: land there first.
            if (
              focusQuestionId !== null &&
              focusLinkedQuestion(focusQuestionId)
            ) {
              e.preventDefault();
              return;
            }
            // An open question is why the developer is here: land on its box.
            if (firstBox.current !== null) {
              e.preventDefault();
              firstBox.current.focus();
            }
          }}
          onCloseAutoFocus={onCloseAutoFocus}
        >
          <SheetHeader className="pr-12">
            {isBoardCard(card) ? (
              <>
                <SheetTitle className="text-lg break-words">
                  {card.title}
                </SheetTitle>
                <SheetDescription>
                  In {card.column}
                  {card.branch !== null && <> · branch {card.branch}</>}
                </SheetDescription>
              </>
            ) : (
              <>
                <SheetTitle>{card.step_key}</SheetTitle>
                <SheetDescription>
                  Run {card.run_id} · {card.column}
                </SheetDescription>
              </>
            )}
            {/* Always mounted: a live region inserted with its text is not announced. */}
            <p
              ref={statusRef}
              role="status"
              tabIndex={-1}
              data-testid="kanban-answer-status"
              className="text-sm font-medium text-foreground focus-visible:outline-2 focus-visible:outline-ring"
            >
              {savedText}
            </p>
          </SheetHeader>
          <div className="flex flex-col gap-4 px-6 pb-6">
            {isBoardCard(card) && card.body.trim() !== "" && (
              <More summary="About this card">{card.body}</More>
            )}
            <Section title={`Questions (${card.questions.length})`}>
              {card.questions.length === 0 ? (
                <p className="text-muted-foreground">No questions.</p>
              ) : (
                <ul className="flex flex-col gap-3">
                  {card.questions.map((q, i) => (
                    <QuestionItem
                      key={q.id}
                      cardId={card.id}
                      question={q}
                      index={i}
                      questions={card.questions}
                      client={client}
                      onAnswered={(outcome) => answered(card.id, outcome)}
                      boxRef={q === firstOpen ? firstBox : undefined}
                      linked={q.id === focusQuestionId}
                    />
                  ))}
                </ul>
              )}
            </Section>
            {/* A board card's empty thread is noise; a step's says it has none. */}
            <Entries
              title="Comments"
              entries={card.comments}
              empty={board ? null : "No comments."}
            />
            <Entries
              title="Outcome"
              entries={card.outcomes}
              empty={board ? null : "No outcome yet."}
            />
            {/* A run's card is its run's projection; only a board card is deleted. */}
            {isBoardCard(card) && (
              <DeleteCard
                key={card.id}
                card={card}
                client={client}
                onDeleted={onDeleted}
              />
            )}
          </div>
        </SheetContent>
      )}
    </Sheet>
  );
}
