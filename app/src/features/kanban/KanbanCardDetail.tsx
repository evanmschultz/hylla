/**
 * One card's thread in a side panel: its questions with the answers that settle
 * them, its comments and outcomes, and an answer box on each open question.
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
import {
  type CardAnswerOutcome,
  type HyllaClient,
  HyllaClientError,
  type KanbanCard,
  type KanbanEntry,
  type KanbanFreeCard,
  type KanbanQuestion,
} from "@/lib/hylla";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { Cancel01Icon } from "@hugeicons/core-free-icons";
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

/**
 * Each state belongs to one attempt. `checking` is a send that got no reply:
 * it timed out, or the link dropped after it left. The desktop may still have
 * recorded it, so the board is read again before anything turns red, and
 * `reads` and `misses` are the board's counts then. `boardError` is set when
 * the wait ended on a board read failing rather than landing.
 */
type AnswerState =
  | { kind: "idle" }
  | { kind: "sending" }
  | {
      kind: "checking";
      reads: number;
      misses: number;
      message: string;
      dropped: boolean;
    }
  | {
      kind: "failed";
      message: string;
      unsure: boolean;
      away?: boolean;
      boardError?: string;
    }
  | { kind: "answered" };

/** Gave up waiting, which says nothing about whether the answer landed. */
function noReply(err: unknown): boolean {
  return err instanceof HyllaClientError && err.timeoutMs !== undefined;
}

/** The link dropped with the answer already sent: it may have landed. */
function droppedUnderway(err: unknown): boolean {
  return (
    err instanceof HyllaClientError &&
    isLinkFailure(err.cause) &&
    !neverSent(err.cause)
  );
}

/** The phone's link was down, so the answer never left the phone. */
function linkAway(err: unknown): boolean {
  return err instanceof HyllaClientError && neverSent(err.cause);
}

/** The answer box for one open question. */
function AnswerForm({
  cardId,
  question,
  headline,
  client,
  onAnswered,
  onStale,
  reads,
  misses,
  boardError,
  boxRef,
}: {
  cardId: string;
  question: KanbanQuestion;
  headline: string;
  client: HyllaClient;
  onAnswered: (outcome: CardAnswerOutcome) => void;
  onStale?: () => void;
  reads: number;
  misses: number;
  boardError: string | null;
  boxRef?: Ref<HTMLTextAreaElement>;
}): ReactElement | null {
  const boxId = useId();
  const [text, setText] = useState("");
  const [state, setState] = useState<AnswerState>({ kind: "idle" });
  // The board keeps polling through a slow send, so the counts that matter are
  // the ones when the send gave up, not when it began.
  const countsNow = useRef({ reads, misses });
  countsNow.current = { reads, misses };
  const sending = state.kind === "sending" || state.kind === "checking";
  // The server refuses a blank answer too; refusing here spares the round trip.
  const sendable = text.trim() !== "" && !sending;

  // A read after the timeout that leaves this box on screen is the answer: the
  // board does not hold it. One that holds it unmounts this form instead.
  // A read that failed with the link up ends the wait too: the board may stay
  // unreadable, and waiting on it would hold the box locked indefinitely.
  if (state.kind === "checking" && reads !== state.reads) {
    setState({ kind: "failed", message: state.message, unsure: true });
  } else if (state.kind === "checking" && misses !== state.misses) {
    setState({
      kind: "failed",
      message: state.message,
      unsure: true,
      boardError: boardError ?? undefined,
    });
  }

  const submit = async (): Promise<void> => {
    if (!sendable) return;
    setState({ kind: "sending" });
    try {
      const outcome = await client.kanbanCardAnswer(cardId, question.id, text);
      setState({ kind: "answered" });
      onAnswered(outcome);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      const dropped = droppedUnderway(err);
      setState(
        noReply(err) || dropped
          ? { kind: "checking", ...countsNow.current, message, dropped }
          : { kind: "failed", message, unsure: false, away: linkAway(err) },
      );
      // A refusal can be the board moving on under this box, as a timeout
      // can be an answer that landed late: either way the board is re-read.
      onStale?.();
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
      {state.kind === "checking" && (
        <p
          role="status"
          data-testid="kanban-answer-checking"
          className="text-sm text-muted-foreground"
        >
          {state.dropped
            ? "The link dropped before your computer replied. Checking the board once it's back…"
            : "No reply yet. Checking the board…"}
        </p>
      )}
      {state.kind === "failed" && (
        <Alert
          variant="destructive"
          data-tone="error"
          className="flex items-start gap-2"
        >
          <div className="min-w-0 flex-1">
            <AlertTitle>
              {state.away
                ? "Not sent"
                : state.unsure
                  ? "Answer did not arrive"
                  : "Answer refused"}
            </AlertTitle>
            <AlertDescription>
              {state.away
                ? "The phone can't reach your computer right now. Your text is kept; send it again once it's back."
                : state.unsure
                  ? state.boardError !== undefined
                    ? "The desktop did not reply, and the board could not be read to check. Your text is kept; send it again."
                    : "The desktop did not reply, and the board does not show it. Your text is kept; send it again."
                  : refusalReason(state.message)}
            </AlertDescription>
            {state.boardError !== undefined && (
              <p className="text-sm break-words">
                Board read failed: {state.boardError}
              </p>
            )}
            {state.unsure && <More summary="Details">{state.message}</More>}
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            aria-label="Dismiss this error"
            className="size-11 shrink-0"
            onClick={() => setState({ kind: "idle" })}
          >
            <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
          </Button>
        </Alert>
      )}
      <Button type="submit" disabled={!sendable} className="self-start">
        {state.kind === "checking"
          ? "Checking…"
          : state.kind === "sending"
            ? "Sending…"
            : "Send answer"}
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
  onStale,
  reads,
  misses,
  boardError,
  boxRef,
  linked,
}: {
  cardId: string;
  question: KanbanQuestion;
  index: number;
  questions: KanbanQuestion[];
  client: HyllaClient;
  onAnswered: (outcome: CardAnswerOutcome) => void;
  onStale?: () => void;
  reads: number;
  misses: number;
  boardError: string | null;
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
          onStale={onStale}
          reads={reads}
          misses={misses}
          boardError={boardError}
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

/**
 * @param card the card shown; `null` closes the panel
 * @param onClose the developer dismissed the panel (Esc, overlay, close button)
 * @param onAnswered an answer was accepted, so the board is stale
 * @param onStale an answer failed or went unanswered, so the board may be stale
 * @param reads board reads landed so far; a send that got no reply waits for the next
 * @param misses board reads failed with the link up; one after a send that got no
 *   reply ends the wait, since the board may not be readable again soon
 * @param boardError why the last board read failed, shown when the wait ends on it
 * @param onCloseAutoFocus where focus goes on close; defaults to Radix's own
 * @param focusQuestionId the question a tapped push opened; focus lands on it
 */
export function KanbanCardDetail({
  card,
  client,
  onClose,
  onAnswered,
  onStale,
  reads = 0,
  misses = 0,
  boardError = null,
  onCloseAutoFocus,
  focusQuestionId = null,
}: {
  card: DetailCard | null;
  client: HyllaClient;
  onClose: () => void;
  onAnswered: () => void;
  onStale?: () => void;
  reads?: number;
  misses?: number;
  boardError?: string | null;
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
          // Only the body scrolls: with the keyboard up the panel is short,
          // and a scrolling header slides the title and Close under the
          // status bar, out of reach.
          className="data-[side=right]:w-full data-[side=right]:sm:max-w-md"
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
          <SheetHeader className="pr-16">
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
          <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-6 pb-6">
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
                      onStale={onStale}
                      reads={reads}
                      misses={misses}
                      boardError={boardError}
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
          </div>
        </SheetContent>
      )}
    </Sheet>
  );
}
