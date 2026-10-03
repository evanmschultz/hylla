/**
 * One card's thread in a side panel: its questions with the answers that settle
 * them, its comments and outcomes, and an answer box on each open question. A
 * board card can also be deleted from the end of it, after one confirming
 * question. The header gives its room to the question while an answer is
 * typed on a phone (`useCardHeader`).
 *
 * Two card shapes share it. A run's step card is headed by its step key, and an
 * answer resumes the run waiting at its gate, so the call holds until that run
 * stops. A board card is tied to no run: it is headed by its title, and an
 * answer is only recorded. Either way the board then re-reads the work graph.
 *
 * Each question leads with one line; the full text is on request, so a long
 * question never lands on the reader first (HYLLA.md Rule Zero). Opened, it
 * scrolls under its answer box, which stays pinned in view, so the developer
 * reads and types at once. The box and the panel are sized to preference, by
 * drag or by keyboard, and the choice is remembered.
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
import { Button, focusWithRing } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { clampSize, ResizeHandle } from "@/components/ui/resize-handle";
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
  type KanbanColumn,
  type KanbanEntry,
  type KanbanFreeCard,
  type KanbanQuestion,
} from "@/lib/hylla";
import {
  clearFieldDraft,
  fieldDraftKey,
  readFieldDraftsUnder,
  useFieldDraft,
} from "@/lib/fieldDraft";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { useKeyboardKeys } from "@/mobile/KeyboardKeysBar";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { usePreferredSize } from "@/modules/workbench/usePreferredSize";
import {
  ArrowDown01Icon,
  Cancel01Icon,
  Delete02Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type CSSProperties,
  type FormEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  type Ref,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import {
  AttachmentContext,
  AttachmentList,
  type AttachmentStore,
  AttachmentViewer,
  createAttachmentStore,
  LINK_NOTE,
  type Viewing,
} from "./Attachments";
import { columnLabel, isBoardCard, questionText } from "./board";
import { useCardHeader } from "./useCardHeader";

/** Either card the board shows. */
export type DetailCard = KanbanCard | KanbanFreeCard;

/** Where the sizes the developer chose are kept, beside the sidebar widths. */
export const ANSWER_HEIGHT_KEY = "kanban.answer.height";
export const SHEET_WIDTH_KEY = "kanban.card-sheet.width";

/** About one line: the smallest the box is dragged to, and what it rests at. */
export const ANSWER_MIN_PX = 48;
/**
 * The least a pinned box must be able to grow to: about four lines. With less
 * room than that it would be held to a line or two, and the line above the
 * one being typed could never show; it scrolls with the question instead.
 */
export const ANSWER_GROW_MIN_PX = 96;
/** About four lines of the question, kept on screen above a pinned box. */
export const QUESTION_MIN_PX = 96;
/** The panel's own width, and the narrowest it can be dragged to. */
export const SHEET_DEFAULT_PX = 448;
export const SHEET_MIN_PX = 360;

const NO_COLUMNS: readonly KanbanColumn[] = [];
const NONE_SENT: Readonly<Record<string, KanbanEntry>> = {};

/** The header while it is out of the way: no room taken, nothing drawn, and
 * everything in it still there for a screen reader and for focus. */
const HEADER_AWAY: CSSProperties = {
  position: "absolute",
  width: 1,
  height: 1,
  padding: 0,
  margin: -1,
  overflow: "hidden",
  clipPath: "inset(50%)",
  whiteSpace: "nowrap",
  border: 0,
};

/** Leaves a strip of the board showing, so the panel still reads as a panel. */
function sheetMax(windowWidth: number): number {
  return Math.max(SHEET_MIN_PX, windowWidth - 48);
}

function onWindowResize(onChange: () => void): () => void {
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}

/** The window's width, re-read whenever the window is resized. */
function useWindowWidth(): number {
  return useSyncExternalStore(onWindowResize, () => window.innerWidth);
}

/** Whether the answer form is pinned, and the tallest its box may be. */
export interface AnswerLimits {
  pinned: boolean;
  cap: number;
}

/**
 * From the height of the scroller the form sits in and of the form's own rows
 * around the box (grip, label, Send). Pinned, the box always leaves
 * `QUESTION_MIN_PX` of question above it. A scroller too short for both —
 * the app's shortest window is — does not pin the box: it scrolls with the
 * question, which the reader can then see whole, and fits the scroller.
 */
export function answerLimits(
  scrollerPx: number,
  chromePx: number,
): AnswerLimits {
  const room = Math.floor(scrollerPx - chromePx - QUESTION_MIN_PX);
  if (room >= ANSWER_GROW_MIN_PX) return { pinned: true, cap: room };
  return {
    pinned: false,
    cap: Math.max(ANSWER_GROW_MIN_PX, Math.floor(scrollerPx - chromePx)),
  };
}

/**
 * Marks `panel` with `data-card-tight` while its body, under the whole
 * header, is too short for the open answer box at its smallest together with
 * its Send. `phoneInputs.css` then gives most of the header's height to the
 * answer while the keyboard is up: a title that wraps, on a zoomed phone,
 * otherwise leaves Send under the keyboard however the body scrolls.
 *
 * Decided with the header whole, so the header giving way never feeds back
 * into the decision. The flip is read and undone inside one task, before any
 * paint.
 */
export function markTightPanel(panel: HTMLElement): void {
  delete panel.dataset.cardTight;
  const body = panel.querySelector('[data-testid="kanban-card-body"]');
  const form = panel.querySelector('[data-testid="kanban-answer-form"]');
  const box = form?.querySelector("textarea");
  const send = form?.querySelector('[type="submit"]');
  if (!body || !box || !send) return;
  const need =
    ANSWER_GROW_MIN_PX +
    Math.max(
      0,
      send.getBoundingClientRect().bottom - box.getBoundingClientRect().bottom,
    );
  if (body.clientHeight < need) panel.dataset.cardTight = "";
}

/**
 * The height the developer dragged the answer box to, within `cap`. It is the
 * box's height even below what the text needs, which then scrolls inside: a
 * box that will not shrink cannot give room back to the question. Untouched
 * (`null`), the box is one line and grows with its text (`Textarea`).
 */
export function chosenBoxHeight(
  chosen: number | null,
  cap: number,
): number | null {
  return chosen === null ? null : clampSize(chosen, ANSWER_MIN_PX, cap);
}

/** The surface every kept answer is named under, then its card and question. */
const ANSWER_SURFACE = "board-answer";

/** One open question's answer, kept until it is sent (`fieldDraft.ts`). */
export function answerDraftKey(cardId: string, questionId: string): string {
  return fieldDraftKey(ANSWER_SURFACE, cardId, questionId);
}

function setRef<T>(ref: Ref<T> | undefined, value: T | null): void {
  if (typeof ref === "function") ref(value);
  else if (ref != null) (ref as { current: T | null }).current = value;
}

function Entry({ entry }: { entry: KanbanEntry }): ReactElement {
  return (
    <li
      data-entry-id={entry.id}
      className="flex flex-col gap-1.5 rounded-md border px-2 py-1.5"
    >
      <p className="whitespace-pre-wrap">{entry.body}</p>
      <AttachmentList attachments={entry.attachments} />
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

/**
 * Puts `text` on the clipboard and says so. Where the clipboard refuses, it
 * says that instead: the text beside it can still be selected by hand.
 */
function CopyText({ text }: { text: string }): ReactElement {
  const [said, setSaid] = useState<"copied" | "refused" | null>(null);
  return (
    <>
      <Button
        type="button"
        variant="outline"
        size="touch"
        onClick={() => {
          const done = navigator.clipboard?.writeText(text);
          if (done === undefined) setSaid("refused");
          else
            done.then(
              () => setSaid("copied"),
              () => setSaid("refused"),
            );
        }}
      >
        Copy my text
      </Button>
      {/* Always mounted: a live region inserted with its text is not announced. */}
      <span role="status" className="text-sm text-muted-foreground">
        {said === "copied"
          ? "Copied."
          : said === "refused"
            ? "Couldn't copy. Select the text and copy it."
            : null}
      </span>
    </>
  );
}

/**
 * Whether `text`, kept for `question`, is stranded on it: the question has
 * answers and none of them is this text. An answer of the same words is the
 * text having landed, as a slow send can.
 */
export function strandedOn(question: KanbanQuestion, text: string): boolean {
  if (question.answers.length === 0 || text.trim() === "") return false;
  return !question.answers.some((a) => a.body.trim() === text.trim());
}

/** A question's kept answer: the text, its setter, and "it was sent". */
type AnswerDraft = ReturnType<typeof useFieldDraft>;

/**
 * How far to scroll a view so the span from `top` to `bottom` shows in it:
 * the least that does, in CSS px, down positive. A span too tall for the view
 * keeps its bottom edge in, which is where its newest line is.
 */
export function scrollToShow(
  view: { top: number; bottom: number },
  top: number,
  bottom: number,
): number {
  // Whole px, rounded towards showing more: WebKit keeps a scroll offset as
  // a whole number, and would leave the last part of a pixel out of view.
  const below = bottom - view.bottom;
  if (below > 0) return Math.ceil(below);
  const up = Math.min(Math.ceil(view.top - top), Math.floor(-below));
  return up > 0 ? -up : 0;
}

/**
 * The answer box for one question. `closed` is a question that was answered
 * or withdrawn while this box held other text: the box stays, with the text
 * still in it, and says so instead of offering to send. Who closed it is not
 * known here: a send of this reader's that got no reply can land after the
 * text was changed.
 */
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
  draft,
  closed = false,
}: {
  cardId: string;
  question: KanbanQuestion;
  headline: string;
  client: HyllaClient;
  /** The answer landed; `text` is what was sent. */
  onAnswered: (outcome: CardAnswerOutcome, text: string) => void;
  onStale?: () => void;
  reads: number;
  misses: number;
  boardError: string | null;
  boxRef?: Ref<HTMLTextAreaElement>;
  /**
   * Kept on the device until sent: closing the card, leaving the screen, a
   * dropped link and a relaunch all leave the answer as it was typed.
   */
  draft: AnswerDraft;
  closed?: boolean;
}): ReactElement | null {
  const boxId = useId();
  const [text, setText, draftSent] = draft;
  const [state, setState] = useState<AnswerState>({ kind: "idle" });
  const [chosen, choose] = usePreferredSize(ANSWER_HEIGHT_KEY);
  const form = useRef<HTMLFormElement | null>(null);
  const box = useRef<HTMLTextAreaElement | null>(null);
  // The height the box grew to, for the grip beside it to report.
  const [grownPx, setGrownPx] = useState(ANSWER_MIN_PX);
  const [limits, setLimits] = useState<AnswerLimits>({
    pinned: true,
    cap: Number.MAX_SAFE_INTEGER,
  });
  const fixed = chosenBoxHeight(chosen, limits.cap);
  const height = fixed ?? grownPx;
  // A keyboard shortcut is no use where there is no keyboard to press it on.
  const shortcutHint = !isPhoneBuild();
  const attachBox = useCallback(
    (el: HTMLTextAreaElement | null) => {
      box.current = el;
      setRef(boxRef, el);
    },
    [boxRef],
  );

  // What room the panel leaves, read from the real layout: the panel's
  // height, the window and the rows around the box all change it.
  const measure = useCallback(() => {
    const el = box.current;
    const outer = form.current;
    if (el === null || outer === null) return;
    const scroller = outer.closest<HTMLElement>(
      '[data-testid="kanban-card-body"]',
    );
    if (scroller === null) return;
    const next = answerLimits(
      scroller.clientHeight,
      outer.offsetHeight - el.offsetHeight,
    );
    setLimits((was) =>
      was.pinned === next.pinned && was.cap === next.cap ? was : next,
    );
  }, []);
  useLayoutEffect(measure);
  useEffect(() => {
    const scroller = form.current?.closest('[data-testid="kanban-card-body"]');
    const observer =
      typeof ResizeObserver === "undefined" || scroller == null
        ? null
        : new ResizeObserver(measure);
    if (scroller != null) observer?.observe(scroller);
    const stop = onWindowResize(measure);
    return () => {
      stop();
      observer?.disconnect();
    };
  }, [measure]);
  // The board keeps polling through a slow send, so the counts that matter are
  // the ones when the send gave up, not when it began.
  const countsNow = useRef({ reads, misses });
  countsNow.current = { reads, misses };
  // The question closing under a box being typed in puts its answer above the
  // box and takes the room that pinned it. On a phone with the keyboard up
  // that leaves the box, and the lines saying what became of its text, under
  // the keyboard. The reader's place is the box: it is kept in view, with
  // what the form now says and offers under it.
  const wasClosed = useRef(closed);
  const settling = useRef(false);
  // biome-ignore lint/correctness/useExhaustiveDependencies: the limits re-lay the form out, and the place is kept through that too.
  useLayoutEffect(() => {
    if (closed && !wasClosed.current) settling.current = true;
    wasClosed.current = closed;
    const scroller = form.current?.closest<HTMLElement>(
      '[data-testid="kanban-card-body"]',
    );
    if (!settling.current || !scroller || !form.current || !box.current) {
      return;
    }
    scroller.scrollTop += scrollToShow(
      scroller.getBoundingClientRect(),
      box.current.getBoundingClientRect().top,
      form.current.getBoundingClientRect().bottom,
    );
    // Once the form has settled the view is the reader's to scroll again.
    const settled = requestAnimationFrame(() => {
      settling.current = false;
    });
    return () => cancelAnimationFrame(settled);
  }, [closed, limits]);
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
    if (!sendable || closed) return;
    setState({ kind: "sending" });
    try {
      const outcome = await client.kanbanCardAnswer(cardId, question.id, text);
      // Sent: the one moment the kept copy goes, and the text with it, so
      // the answered question never reads as still holding text to send.
      draftSent();
      setText("");
      setState({ kind: "answered" });
      onAnswered(outcome, text);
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

  // The phone's keyboard has no chord to send with, so Send rides on the bar
  // above it, where it stays in reach however the box grows.
  const declareKeys = useKeyboardKeys(
    closed
      ? []
      : [
          {
            id: "send",
            label: "Send",
            title: "Send your answer",
            disabled: !sendable,
            run: () => void submit(),
          },
        ],
  );
  const attachForm = useCallback(
    (el: HTMLFormElement | null) => {
      form.current = el;
      declareKeys(el);
    },
    [declareKeys],
  );

  // Plain Enter keeps its newline; the modifier chord is the keyboard submit.
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>): void => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void submit();
    }
  };

  // The panel announces the outcome; the question re-renders answered on the next read.
  if (state.kind === "answered") return null;

  // Pinned to the bottom of the panel's scroller while its question is on
  // screen, so a long question can be read and answered at once. Its own
  // background hides the text scrolling under it.
  return (
    <form
      ref={attachForm}
      onSubmit={onSubmit}
      data-testid="kanban-answer-form"
      className={`${
        limits.pinned ? "sticky bottom-0 z-10" : "relative"
      } -mx-3 flex flex-col gap-1.5 border-t bg-popover px-3 pb-2`}
    >
      <ResizeHandle
        label="Resize answer box"
        value={height}
        min={ANSWER_MIN_PX}
        max={limits.cap}
        grows="up"
        onResize={choose}
      />
      <Label htmlFor={boxId}>Your answer</Label>
      <Textarea
        id={boxId}
        ref={attachBox}
        aria-label={`Your answer to: ${headline}`}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
        disabled={sending}
        aria-describedby={shortcutHint && !closed ? `${boxId}-hint` : undefined}
        // One line until there is more to say, so the question stays in
        // view; a height the developer dragged it to is kept as it is.
        autoGrow={fixed === null}
        maxHeight={limits.cap}
        onHeightChange={setGrownPx}
        style={fixed === null ? undefined : { height: fixed }}
        className="min-h-0 overflow-y-auto"
      />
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
            {/* Each line is about this attempt, never about the text: an
                earlier send of the same text may have landed, so the text
                is not called unsent and nobody is told to send it again. */}
            <AlertTitle>
              {state.away
                ? "The link is down"
                : state.unsure
                  ? "No reply to your answer"
                  : "Answer refused"}
            </AlertTitle>
            <AlertDescription>
              {state.away
                ? "The phone can't reach your computer right now. Your text is kept."
                : state.unsure
                  ? state.boardError !== undefined
                    ? "The desktop did not reply, and the board could not be read to check. Your text is kept."
                    : // No reply settles nothing, and neither does one board
                      // read: the answer can land later, and a card off the
                      // board is not on it to be read.
                      "The desktop did not reply, so Hylla cannot tell if your answer was saved. Your text is kept."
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
            size="icon-touch"
            aria-label="Dismiss this error"
            onClick={() => setState({ kind: "idle" })}
          >
            <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
          </Button>
        </Alert>
      )}
      {closed ? (
        <>
          {/* One idea per line: what happened, what became of the text. */}
          <p
            role="status"
            data-testid="kanban-answer-closed"
            className="text-sm font-medium"
          >
            This question was answered or withdrawn.
            <br />
            Your text is kept here to copy.
          </p>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <CopyText text={text} />
            <Button
              type="button"
              variant="ghost"
              size="touch"
              onClick={() => setText("")}
            >
              Discard my text
            </Button>
          </div>
        </>
      ) : (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <Button type="submit" disabled={!sendable}>
            {state.kind === "checking"
              ? "Checking…"
              : state.kind === "sending"
                ? "Sending…"
                : "Send answer"}
          </Button>
          {shortcutHint && (
            <p id={`${boxId}-hint`} className="text-xs text-muted-foreground">
              Ctrl+Enter or ⌘+Enter sends.
            </p>
          )}
        </div>
      )}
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
 * Whether a card puts focus in an answer box by itself. On the phone build it
 * never does: focus in a box raises the keyboard, and iOS selects no text
 * outside a focused field, so the first hold on the question would put the
 * keyboard away instead of selecting. There the box takes focus at a tap.
 */
function focusesBoxUnasked(): boolean {
  return !isPhoneBuild();
}

/**
 * Moves focus to the question a tapped push named — its answer box when it is
 * open and the build focuses one unasked — and brings it into view. `false`
 * when the panel does not hold it.
 */
function focusLinkedQuestion(questionId: string): boolean {
  const panel = document.querySelector('[data-testid="kanban-card-detail"]');
  const item = [
    ...(panel?.querySelectorAll<HTMLElement>("[data-question-id]") ?? []),
  ].find((el) => el.dataset.questionId === questionId);
  if (item === undefined) return false;
  const box = item.querySelector("textarea");
  if (box === null || !focusesBoxUnasked()) item.focus();
  else focusAnswerBox(box);
  item.scrollIntoView?.({ block: "center" });
  return true;
}

/** What a press must still reach: it types, or it acts on being focused. */
const TAKES_FOCUS =
  'input, textarea, select, button, a, label, [role="button"], [role="separator"], [contenteditable]';

/**
 * Whether a press on the card should leave focus where it is. The panel and
 * each question take focus themselves, for a jump or a tapped push to land
 * on. So a tap on plain text moves focus to them, off the answer box, and the
 * phone's keyboard goes away: reading on, or opening "Show full question",
 * hides what was being typed into. While a box in the card is being typed in,
 * a press on anything that is not itself a control keeps the box focused.
 *
 * The phone build only: with a mouse, the same press starts a drag selection.
 */
export function keepsTypingFocus(
  panel: HTMLElement,
  target: EventTarget | null,
  active: Element | null,
): boolean {
  if (!isPhoneBuild()) return false;
  if (!(active instanceof HTMLTextAreaElement) || !panel.contains(active)) {
    return false;
  }
  if (!(target instanceof Element) || !panel.contains(target)) return false;
  return target.closest(TAKES_FOCUS) === null;
}

/** A press held this long is a hold, not a tap. */
export const HOLD_TO_SELECT_MS = 400;
/** A finger drifting further than this is a scroll, not a hold. */
const HOLD_SLOP_PX = 10;

/**
 * A finger HELD on the card's text while a box is being typed in puts the
 * keyboard away. iOS selects no text outside a field that has focus, however
 * long the press, so holding to select would do nothing at all; with the
 * field let go, the next hold selects. A tap or a scroll is not a hold and
 * leaves the keyboard up (`keepsTypingFocus`).
 */
function useHoldPutsKeyboardAway(panel: HTMLElement | null): void {
  useEffect(() => {
    if (panel === null || !isPhoneBuild()) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let from: { x: number; y: number } | null = null;
    const cancel = () => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
    };
    const onStart = (e: TouchEvent) => {
      cancel();
      const touch = e.touches[0];
      if (e.touches.length !== 1 || touch === undefined) return;
      if (!keepsTypingFocus(panel, e.target, document.activeElement)) return;
      from = { x: touch.clientX, y: touch.clientY };
      timer = setTimeout(() => {
        timer = null;
        const typing = document.activeElement;
        if (typing instanceof HTMLTextAreaElement && panel.contains(typing))
          typing.blur();
      }, HOLD_TO_SELECT_MS);
    };
    const onMove = (e: TouchEvent) => {
      const touch = e.touches[0];
      if (timer === null || from === null || touch === undefined) return;
      if (
        Math.hypot(touch.clientX - from.x, touch.clientY - from.y) >
        HOLD_SLOP_PX
      )
        cancel();
    };
    const opts = { passive: true } as const;
    panel.addEventListener("touchstart", onStart, opts);
    panel.addEventListener("touchmove", onMove, opts);
    panel.addEventListener("touchend", cancel, opts);
    panel.addEventListener("touchcancel", cancel, opts);
    return () => {
      cancel();
      panel.removeEventListener("touchstart", onStart);
      panel.removeEventListener("touchmove", onMove);
      panel.removeEventListener("touchend", cancel);
      panel.removeEventListener("touchcancel", cancel);
    };
  }, [panel]);
}

/**
 * Focus an answer box with the caret after its text. A kept answer is carried
 * on from where it stopped; WebKit would put the caret before its first word.
 */
function focusAnswerBox(box: HTMLTextAreaElement): void {
  box.focus();
  const end = box.value.length;
  box.setSelectionRange(end, end);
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
  sent,
}: {
  cardId: string;
  question: KanbanQuestion;
  index: number;
  questions: KanbanQuestion[];
  client: HyllaClient;
  onAnswered: (outcome: CardAnswerOutcome, text: string) => void;
  onStale?: () => void;
  reads: number;
  misses: number;
  boardError: string | null;
  boxRef?: Ref<HTMLTextAreaElement>;
  /** The question a tapped push opened. */
  linked: boolean;
  /**
   * The answer this reader sent from here, shown until a board read holds
   * it. A card that left the board is not read again, and its question must
   * not go on saying Open over an answer that was saved.
   */
  sent: KanbanEntry | null;
}): ReactElement {
  const answers =
    question.answers.length > 0 || sent === null ? question.answers : [sent];
  const open = answers.length === 0;
  const { headline, detail } = questionText(question);
  const headingId = useId();
  const draft = useFieldDraft(answerDraftKey(cardId, question.id));
  const [text, , draftSent] = draft;
  // Text kept here on a question that closed with other words: its box
  // stays, so the text is still on screen to read and copy.
  const stranded = strandedOn(question, text);
  // Kept text on a closed question that is not stranded is this reader's own
  // answer, landed after its send gave up: sent, so the kept copy goes.
  useEffect(() => {
    if (!open && !stranded) draftSent();
  }, [open, stranded, draftSent]);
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
      <AttachmentList attachments={question.attachments} />
      {!open && (
        <ul aria-label="Answer" className="flex flex-col gap-1">
          {answers.map((a) => (
            <Entry key={a.id} entry={a} />
          ))}
        </ul>
      )}
      {/* One element for both states, so the box, its text, its focus and
          the keyboard under it all stay when the question closes. */}
      {(open || stranded) && (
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
          draft={draft}
          closed={!open}
        />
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
export function threadIds(card: DetailCard): string[] {
  return [
    ...card.questions.flatMap((q) => [q.id, ...q.answers.map((a) => a.id)]),
    ...card.comments.map((c) => c.id),
    ...card.outcomes.map((o) => o.id),
  ];
}

/**
 * Whether `now` lacks something `was` held in its thread. Nothing leaves a
 * card's thread while the card stays: a delete closes the card and its whole
 * thread in one write. A board read that lands while that write does can hold
 * the card with its thread already gone, so a thread that shrank is the card
 * on its way out, never the card.
 */
export function lostThread(was: DetailCard, now: DetailCard): boolean {
  const held = new Set(threadIds(now));
  return threadIds(was).some((id) => !held.has(id));
}

function counted(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

/**
 * What a delete takes with the card, said whatever the card holds today: the
 * kinds of thing first, so nobody learns from a count of zero that a comment
 * added a moment later would have been safe.
 */
export const DELETE_TAKES =
  "Its questions, answers, comments and outcomes go with it.";

/** One plain line counting what is on the card now. */
export function threadSummary(card: KanbanFreeCard): string {
  const open = card.questions.filter((q) => q.answers.length === 0).length;
  const answers = card.questions.reduce((n, q) => n + q.answers.length, 0);
  const parts: string[] = [];
  if (card.questions.length > 0) {
    const questions = counted(card.questions.length, "question", "questions");
    parts.push(open > 0 ? `${questions} (${open} still open)` : questions);
  }
  if (answers > 0) parts.push(counted(answers, "answer", "answers"));
  if (card.comments.length > 0) {
    parts.push(counted(card.comments.length, "comment", "comments"));
  }
  if (card.outcomes.length > 0) {
    parts.push(counted(card.outcomes.length, "outcome", "outcomes"));
  }
  if (parts.length === 0) return "On it now: none of these.";
  const list =
    parts.length === 1
      ? parts[0]
      : `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
  return `On it now: ${list}.`;
}

/**
 * Deletes a board card after one plain question that names the card and what
 * goes with it. Cancel holds focus, so Enter alone never deletes, and Escape
 * cancels; a refusal stays in the panel with the server's reason.
 * The question is asked about the card as it stood when the dialog opened, and
 * the delete names that card version and thread, so a change to either since
 * refuses it rather than going unseen.
 */
function DeleteCard({
  card,
  client,
  onDeleted,
  onDeleting,
}: {
  card: KanbanFreeCard;
  client: HyllaClient;
  onDeleted: (title: string) => void;
  /** Told while this reader's own delete is on its way. */
  onDeleting: (underway: boolean) => void;
}): ReactElement {
  const [state, setState] = useState<DeleteState>({ kind: "idle" });
  const [asked, setAsked] = useState<KanbanFreeCard | null>(null);
  const deleting = state.kind === "deleting";
  const shown = asked ?? card;

  const confirm = async (): Promise<void> => {
    setState({ kind: "deleting" });
    onDeleting(true);
    try {
      await client.kanbanCardDelete(shown.id, shown.version, threadIds(shown));
      setState({ kind: "idle" });
      onDeleted(shown.title);
    } catch (err) {
      onDeleting(false);
      setState({
        kind: "failed",
        message: err instanceof Error ? err.message : String(err),
      });
    }
  };

  return (
    // The last thing in the card, under a rule of its own and closed until
    // asked for: far from Close and from every answer box, so the button is
    // reached on purpose and never by a finger aimed at something else. A
    // short card would otherwise show it just above the keyboard.
    <details data-testid="kanban-card-delete" className="mt-2 border-t pt-1">
      <summary className="cursor-pointer rounded-sm py-3 text-sm text-muted-foreground focus-visible:outline-2 focus-visible:outline-ring">
        Delete this card
      </summary>
      <div className="flex flex-col items-start gap-2 pb-2">
        <p className="text-muted-foreground">
          Removes the card and everything on it.
          <br />
          You are asked before anything is deleted.
        </p>
        {state.kind === "failed" && (
          <Alert
            variant="destructive"
            data-tone="error"
            className="self-stretch"
          >
            <AlertTitle>Delete refused</AlertTitle>
            <AlertDescription>{refusalReason(state.message)}</AlertDescription>
          </Alert>
        )}
        <AlertDialog onOpenChange={(open) => setAsked(open ? card : null)}>
          <AlertDialogTrigger asChild>
            <Button
              variant="outline"
              size="touch"
              className="text-destructive"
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
              const cancel = (
                e.currentTarget as HTMLElement
              ).querySelector<HTMLElement>("[data-delete-cancel]");
              if (cancel !== null) focusWithRing(cancel);
            }}
          >
            <AlertDialogHeader>
              <AlertDialogTitle className="break-words">
                Delete “{shown.title}”?
              </AlertDialogTitle>
              {/* Full width: the header grid otherwise shrinks it to its
                longest word run and wraps each short line. */}
              <AlertDialogDescription className="w-full">
                You lose the card.
                <br />
                {DELETE_TAKES}
                <br />
                {threadSummary(shown)}
                <br />
                This can't be undone.
              </AlertDialogDescription>
            </AlertDialogHeader>
            {/* Stacked, as on a phone, Cancel is last: nearest the thumb,
                where iOS puts it, and the filled, heavier one of the two.
                Delete is outlined above it, so the button the eye lands on
                first is never the one that destroys. The wider gap keeps a
                thumb that falls short of Cancel off Delete. */}
            <AlertDialogFooter className="gap-4 sm:gap-2">
              <AlertDialogCancel
                data-delete-cancel
                variant="default"
                size="touch"
                className="font-semibold"
              >
                Cancel
              </AlertDialogCancel>
              <AlertDialogAction
                variant="outline"
                size="touch"
                className="text-destructive"
                onClick={() => void confirm()}
              >
                Delete card
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </div>
    </details>
  );
}

/**
 * Text typed for a question and still kept. `headline` is the question's, or
 * `null` when the card no longer holds the question the text was typed for.
 * Whether it reached the desktop is not held: a send that got no reply may
 * have landed, and a question that is gone may have taken an answer first, so
 * nothing shown from this may say the text was not sent.
 */
interface KeptText {
  questionId: string;
  headline: string | null;
  text: string;
}

/**
 * Every text kept for a card that its questions do not show as answered:
 * what was typed for an open question, what was left stranded on one that
 * closed with other words, and what was typed for a question the card no
 * longer holds.
 * Read from the device's store, not from the card's questions: a card read
 * while it was being deleted holds no questions, and the text typed for them
 * is kept all the same.
 *
 * @returns `null` when the store could not be read, which is not "nothing
 *   kept"
 */
export function keptOn(card: DetailCard): KeptText[] | null {
  const drafts = readFieldDraftsUnder(fieldDraftKey(ANSWER_SURFACE, card.id));
  if (drafts === null) return null;
  const stored = new Map(
    drafts
      .filter((d) => d.ids.length === 1 && d.text.trim() !== "")
      .map((d) => [d.ids[0], d.text]),
  );
  const asked: KeptText[] = [];
  for (const question of card.questions) {
    const text = stored.get(question.id);
    stored.delete(question.id);
    if (
      text !== undefined &&
      (question.answers.length === 0 || strandedOn(question, text))
    )
      asked.push({
        questionId: question.id,
        headline: questionText(question).headline,
        text,
      });
  }
  return [
    ...asked,
    ...[...stored].map(([questionId, text]) => ({
      questionId,
      headline: null,
      text,
    })),
  ];
}

/**
 * Kept text whose question the card no longer holds, so no box shows it.
 * Empty when the store could not be read: there is then no text to show.
 */
export function keptWithoutQuestion(card: DetailCard): KeptText[] {
  return keptOn(card)?.filter((k) => k.headline === null) ?? [];
}

/**
 * Kept text, each in a box that is read-only and never disabled, so it can
 * be selected and copied by hand where the clipboard refuses.
 *
 * @param onDiscard throws away text whose question is gone; without it the
 *   list only shows and copies
 */
function KeptList({
  kept,
  onDiscard,
}: {
  kept: KeptText[];
  onDiscard?: (questionId: string) => void;
}): ReactElement {
  const orphans = kept.filter((k) => k.headline === null);
  return (
    <ul className="flex flex-col gap-3">
      {kept.map((k) => (
        <li key={k.questionId} className="flex flex-col gap-1.5">
          <p className="text-sm break-words">
            {k.headline ?? "Its question is no longer shown."}
          </p>
          <Textarea
            readOnly
            value={k.text}
            aria-label={
              k.headline !== null
                ? `Your text for: ${k.headline}`
                : orphans.length === 1
                  ? "Your kept text"
                  : `Your kept text, ${orphans.indexOf(k) + 1} of ${orphans.length}`
            }
          />
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <CopyText text={k.text} />
            {onDiscard !== undefined && k.headline === null && (
              <Button
                type="button"
                variant="ghost"
                size="touch"
                onClick={() => onDiscard(k.questionId)}
              >
                Discard my text
              </Button>
            )}
          </div>
        </li>
      ))}
    </ul>
  );
}

/**
 * Said over a card that someone else archived or deleted while it was open.
 * The card is not closed for the reader: they are told, shown what they typed
 * so it can be copied, and choose. Keeping it open holds focus, so Enter on a
 * question that just appeared closes nothing.
 */
function CardGone({
  card,
  open,
  onKeep,
  onClose,
}: {
  card: DetailCard;
  open: boolean;
  onKeep: () => void;
  onClose: () => void;
}): ReactElement {
  const kept = open ? keptOn(card) : [];
  // A store that could not be asked has not said anything was typed either.
  // An empty one says what is kept, not what was typed: an answer that was
  // sent and saved leaves nothing kept.
  const said =
    kept === null
      ? "Hylla could not check for text you typed."
      : kept.length === 0
        ? "Nothing you typed is kept here."
        : "What you typed is kept here to copy.";
  return (
    <AlertDialog open={open} onOpenChange={(next) => !next && onKeep()}>
      <AlertDialogContent
        data-testid="kanban-card-gone-ask"
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          const keep = (
            e.currentTarget as HTMLElement
          ).querySelector<HTMLElement>("[data-gone-keep]");
          if (keep !== null) focusWithRing(keep);
        }}
      >
        <AlertDialogHeader>
          <AlertDialogTitle className="break-words">
            This card is no longer on the board
          </AlertDialogTitle>
          <AlertDialogDescription className="w-full">
            Someone archived or deleted it while you had it open.
            <br />
            {said}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {kept !== null && kept.length > 0 && <KeptList kept={kept} />}
        <AlertDialogFooter className="gap-4 sm:gap-2">
          <AlertDialogCancel
            data-gone-keep
            variant="default"
            size="touch"
            className="font-semibold"
          >
            Keep it open
          </AlertDialogCancel>
          <AlertDialogAction variant="outline" size="touch" onClick={onClose}>
            Close the card
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

/**
 * @param card the card shown; `null` closes the panel
 * @param gone the card left the board while open: archived or deleted by
 *   someone else. It stays on screen as it last was, and says so.
 * @param onClose the developer dismissed the panel (Esc, overlay, close button)
 * @param onAnswered an answer was accepted, so the board is stale
 * @param onDeleted a board card was deleted; receives its title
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
  gone = false,
  client,
  onClose,
  onAnswered,
  onDeleted,
  onStale,
  reads = 0,
  misses = 0,
  boardError = null,
  onCloseAutoFocus,
  focusQuestionId = null,
  columns = NO_COLUMNS,
}: {
  card: DetailCard | null;
  gone?: boolean;
  /** The board's declared columns, for the words the card's column shows by. */
  columns?: readonly KanbanColumn[];
  client: HyllaClient;
  onClose: () => void;
  onAnswered: () => void;
  onDeleted: (title: string) => void;
  onStale?: () => void;
  reads?: number;
  misses?: number;
  boardError?: string | null;
  onCloseAutoFocus?: (e: Event) => void;
  focusQuestionId?: string | null;
}): ReactElement {
  const firstBox = useRef<HTMLTextAreaElement>(null);
  const statusRef = useRef<HTMLParagraphElement>(null);
  // The phone's panel is the whole screen; a width is a desktop choice.
  const widthChoice = !isPhoneBuild();
  const [chosenWidth, chooseWidth] = usePreferredSize(SHEET_WIDTH_KEY);
  const widthMax = sheetMax(useWindowWidth());
  const width = clampSize(
    chosenWidth ?? SHEET_DEFAULT_PX,
    SHEET_MIN_PX,
    widthMax,
  );
  // Keyed by card: a message belongs to the card it was sent from.
  const [saved, setSaved] = useState<{ cardId: string; text: string } | null>(
    null,
  );
  const firstOpen = card?.questions.find((q) => q.answers.length === 0);
  const board = card !== null && isBoardCard(card);
  const savedText =
    saved !== null && saved.cardId === card?.id ? saved.text : null;
  const cardId = card?.id ?? null;
  // One store per open card: its blobs are released when the card closes.
  const [store, setStore] = useState<AttachmentStore | null>(null);
  const [viewing, setViewing] = useState<Viewing | null>(null);
  // Counts the person's answers to "trust this file?" while the card is open.
  const [answers, setAnswers] = useState(0);
  useEffect(() => {
    setViewing(null);
    if (cardId === null) return;
    const opened = createAttachmentStore(client);
    setStore(opened);
    return () => {
      opened.dispose();
      setStore((s) => (s === opened ? null : s));
    };
  }, [client, cardId]);

  // A tap naming another question on the card already open: no open event
  // fires, so focus moves here.
  const cardOpen = card !== null;
  useEffect(() => {
    if (cardOpen && focusQuestionId !== null) {
      focusLinkedQuestion(focusQuestionId);
    }
  }, [cardOpen, focusQuestionId]);

  // What this reader sent from a card, by question (`QuestionItem`). Keyed by
  // card, as the message above is.
  const [sentFrom, setSentFrom] = useState<{
    cardId: string;
    by: Record<string, KanbanEntry>;
  } | null>(null);
  const sent =
    sentFrom !== null && sentFrom.cardId === card?.id ? sentFrom.by : NONE_SENT;
  const answered = (
    cardId: string,
    questionId: string,
    outcome: CardAnswerOutcome,
    text: string,
  ): void => {
    setSaved({ cardId, text: answeredMessage(outcome) });
    setSentFrom((was) => ({
      cardId,
      by: {
        ...(was?.cardId === cardId ? was.by : NONE_SENT),
        [questionId]: { id: outcome.answer_id, author: "You", body: text },
      },
    }));
    // The answer box just left the page; keep focus where the result is said.
    statusRef.current?.focus();
    onAnswered();
  };

  const cardFiles = card?.attachments ?? [];
  // A discard changes only the device's store, which no render watches: the
  // questions whose text this reader threw away are held here to leave it out.
  const [discarded, setDiscarded] = useState<string[]>([]);
  const orphaned =
    card === null
      ? []
      : keptWithoutQuestion(card).filter(
          (k) => !discarded.includes(k.questionId),
        );

  // This reader's own delete takes the card off the board too, a moment
  // before the panel closes on it; that is not someone else's doing.
  const [deleting, setDeleting] = useState(false);
  const left = gone && !deleting;
  // The card the reader chose to keep open after being told it is gone.
  const [keptId, setKeptId] = useState<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new card starts untold.
  useEffect(() => {
    setKeptId(null);
    setDeleting(false);
  }, [cardId]);
  // Whether the card still holds a question this reader could answer.
  const answerable =
    card?.questions.some((q) => q.answers.length === 0 && !(q.id in sent)) ??
    false;
  // Back on the board, as an unarchive puts it: a later leaving is told anew.
  useEffect(() => {
    if (!gone) setKeptId(null);
  }, [gone]);

  // Re-decided when the keyboard or a turn resizes the panel, and when the
  // card's header or answer box may have changed.
  const [panel, setPanel] = useState<HTMLElement | null>(null);
  const head = useCardHeader(panel, cardId);
  useHoldPutsKeyboardAway(panel);
  useLayoutEffect(() => {
    if (panel !== null) markTightPanel(panel);
  });
  useEffect(() => {
    if (panel === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => markTightPanel(panel));
    observer.observe(panel);
    return () => observer.disconnect();
  }, [panel]);

  return (
    <AttachmentContext.Provider
      value={{
        store,
        open: (attachment, opener) => setViewing({ attachment, opener }),
        answers,
        answered: () => setAnswers((n) => n + 1),
      }}
    >
      <Sheet open={card !== null} onOpenChange={(open) => !open && onClose()}>
        {card !== null && (
          <SheetContent
            ref={setPanel}
            data-testid="kanban-card-detail"
            data-card-id={card.id}
            data-card-kind={board ? "board" : "step"}
            // Gives way to the answer where the keyboard leaves too little
            // room for both (`phoneInputs.css`).
            data-card-panel=""
            data-card-head={head.hidden ? "hidden" : "shown"}
            // Only the body scrolls: with the keyboard up the panel is short,
            // and a scrolling header slides the title and Close under the
            // status bar, out of reach.
            // Below `sm` the panel is the whole width whatever was chosen.
            // Close leaves with the header, or it would sit on the first
            // line of the question; focus on it brings both back.
            className={`[&[data-card-head=hidden]>[data-sheet-close]]:pointer-events-none [&[data-card-head=hidden]>[data-sheet-close]]:opacity-0 ${
              widthChoice
                ? "data-[side=right]:w-full data-[side=right]:sm:w-(--card-sheet-w) data-[side=right]:sm:max-w-[calc(100vw-3rem)]"
                : "data-[side=right]:w-full data-[side=right]:sm:max-w-md"
            }`}
            style={
              widthChoice
                ? ({ "--card-sheet-w": `${width}px` } as CSSProperties)
                : undefined
            }
            onOpenAutoFocus={(e) => {
              // A tapped push named one question: land there first.
              if (
                focusQuestionId !== null &&
                focusLinkedQuestion(focusQuestionId)
              ) {
                e.preventDefault();
                return;
              }
              // An open question is why the developer is here: land on its
              // box, where a box is focused unasked.
              e.preventDefault();
              if (firstBox.current !== null && focusesBoxUnasked()) {
                focusAnswerBox(firstBox.current);
                return;
              }
              // Otherwise the panel itself, never whichever control comes
              // first.
              (e.currentTarget as HTMLElement).focus();
            }}
            onCloseAutoFocus={onCloseAutoFocus}
            onMouseDown={(e) => {
              if (
                keepsTypingFocus(
                  e.currentTarget,
                  e.target,
                  document.activeElement,
                )
              )
                e.preventDefault();
            }}
          >
            <SheetHeader
              className="pr-16"
              // Out of the way, it takes no room and is not drawn, and is
              // still read out: the title names the panel, and the status
              // line still announces. Inline, so no stylesheet outranks it.
              style={head.hidden ? HEADER_AWAY : undefined}
            >
              {isBoardCard(card) ? (
                <>
                  <SheetTitle className="text-lg break-words">
                    {card.title}
                  </SheetTitle>
                  <div data-card-head-extra="">
                    <SheetDescription className="[overflow-wrap:anywhere]">
                      In {columnLabel(columns, card.column)}
                      {card.branch !== null && <> · branch {card.branch}</>}
                    </SheetDescription>
                  </div>
                </>
              ) : (
                <>
                  <SheetTitle>{card.step_key}</SheetTitle>
                  <SheetDescription>
                    Run {card.run_id} · {columnLabel(columns, card.column)}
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
            {head.hidden && (
              // The header, folded to one line: it says which card this is,
              // and a tap brings the whole header back, with Close. Without
              // it nothing on screen says how to leave. Its height is in px
              // so a smaller font cannot shrink the target under 44 pt.
              <button
                type="button"
                data-testid="kanban-card-head-bar"
                onClick={head.show}
                className="flex min-h-[44px] shrink-0 items-center gap-2 border-b px-6 text-left text-sm text-muted-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
              >
                <span className="min-w-0 flex-1 truncate">
                  <span className="sr-only">Show header:</span>
                  {isBoardCard(card) ? card.title : card.step_key}
                </span>
                <HugeiconsIcon
                  icon={ArrowDown01Icon}
                  aria-hidden="true"
                  className="size-5 shrink-0"
                />
              </button>
            )}
            <div
              data-testid="kanban-card-body"
              // No bottom padding: a pinned answer box sticks to the padding's
              // edge, which would leave the question showing below it. The
              // spacer at the end gives the same room.
              // With the header away the first line would touch the top edge.
              className={`flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-6 ${
                head.hidden ? "pt-3" : ""
              }`}
            >
              {left && (
                // A notice, not an error: nothing here failed. An archived
                // card's questions still take an answer and a deleted card's
                // do not, and the board tells the two apart for nobody, so
                // both are said.
                <Alert role="status" data-testid="kanban-card-gone">
                  <AlertTitle>This card is no longer on the board.</AlertTitle>
                  <AlertDescription>
                    Someone archived or deleted it.
                    {answerable && (
                      <>
                        <br />
                        You can still send an answer.
                        <br />
                        An archived card saves it.
                        <br />A deleted card refuses it, and your text stays
                        here.
                      </>
                    )}
                  </AlertDescription>
                </Alert>
              )}
              {isBoardCard(card) && card.body.trim() !== "" && (
                <More summary="About this card">{card.body}</More>
              )}
              {cardFiles.length > 0 && (
                <Section title={`Linked files (${cardFiles.length})`}>
                  <p className="text-muted-foreground">{LINK_NOTE}</p>
                  <AttachmentList attachments={cardFiles} />
                </Section>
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
                        onAnswered={(outcome, text) =>
                          answered(card.id, q.id, outcome, text)
                        }
                        onStale={onStale}
                        reads={reads}
                        misses={misses}
                        boardError={boardError}
                        boxRef={q === firstOpen ? firstBox : undefined}
                        linked={q.id === focusQuestionId}
                        sent={sent[q.id] ?? null}
                      />
                    ))}
                  </ul>
                )}
              </Section>
              {/* No question above holds this text, so no box there shows it. */}
              {orphaned.length > 0 && (
                <Section title="Text kept from this card">
                  <KeptList
                    kept={orphaned}
                    onDiscard={(questionId) => {
                      clearFieldDraft(answerDraftKey(card.id, questionId));
                      setDiscarded((was) => [...was, questionId]);
                    }}
                  />
                </Section>
              )}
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
              {/* Only a board card is deleted; a run's card is its run's
                  projection. */}
              {isBoardCard(card) && (
                <DeleteCard
                  key={card.id}
                  card={card}
                  client={client}
                  onDeleted={onDeleted}
                  onDeleting={setDeleting}
                />
              )}
              <div aria-hidden className="h-2 shrink-0" />
            </div>
            <AttachmentViewer
              viewing={viewing}
              onClose={() => setViewing(null)}
            />
            <CardGone
              card={card}
              open={left && keptId !== card.id}
              onKeep={() => setKeptId(card.id)}
              onClose={onClose}
            />
            {widthChoice && (
              <ResizeHandle
                label="Resize panel"
                value={width}
                min={SHEET_MIN_PX}
                max={widthMax}
                grows="left"
                onResize={chooseWidth}
                className="absolute inset-y-0 left-0 z-20 hidden -translate-x-1/2 sm:flex"
              />
            )}
          </SheetContent>
        )}
      </Sheet>
    </AttachmentContext.Provider>
  );
}
