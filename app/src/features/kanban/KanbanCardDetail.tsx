/**
 * One card's thread, shown in the board's own area in place of the columns
 * (DL-460): its questions with the answers that settle them, its comments and
 * outcomes, and an answer box on each open question. Back, Escape, or the
 * phone's back gesture returns to the board. Nothing is drawn over the board,
 * so nothing on screen jumps or changes size. A board card can also be
 * deleted from the end of it, after one confirming question. The header gives
 * its room to the question while an answer is typed on a phone
 * (`useCardHeader`).
 *
 * Two card shapes share it. A run's step card is headed by its step key, and an
 * answer resumes the run waiting at its gate, so the call holds until that run
 * stops. A board card is tied to no run: it is headed by its title, and an
 * answer is only recorded. Either way the board then re-reads the work graph.
 *
 * Each question leads with one line; the full text is on request, so a long
 * question never lands on the reader first (HYLLA.md Rule Zero). Its answer
 * box sits under it in the flow: one line, growing with the text to
 * `ANSWER_MAX_LINES`, then scrolling inside.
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
} from "@/components/ui/alert-dialog";
import { Button, focusWithRing } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { useBack } from "@/lib/back";
import {
  clearFieldDraft,
  fieldDraftKey,
  readFieldDraftsUnder,
  useFieldDraft,
} from "@/lib/fieldDraft";
import {
  type CardAnswerOutcome,
  type CardChangeOutcome,
  type HyllaClient,
  HyllaClientError,
  type KanbanCard,
  type KanbanColumn,
  type KanbanEntry,
  type KanbanFreeCard,
  type KanbanQuestion,
} from "@/lib/hylla";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { KEYBOARD_BAR, useKeyboardKeys } from "@/mobile/KeyboardKeysBar";
import type { LinkedFile } from "@/modules/editor/lib/linkedFiles";
import { applyMark, type MarkdownMark } from "@/modules/markdown/markdownMarks";
import type { HeadingLevel } from "@/modules/markdown/MarkdownText";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useTap } from "@/modules/terminal/lib/useTap";
import {
  Archive02Icon,
  ArrowDown01Icon,
  ArrowLeft01Icon,
  ArrowUp01Icon,
  Cancel01Icon,
  CheckListIcon,
  Delete02Icon,
  HeadingIcon,
  LeftToRightListBulletIcon,
  Link01Icon,
  MoreHorizontalIcon,
  MoveLeftIcon,
  MoveRightIcon,
  MoveToIcon,
  QuoteDownIcon,
  SourceCodeIcon,
  TextBoldIcon,
  TextItalicIcon,
  Tick02Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon, type IconSvgElement } from "@hugeicons/react";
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
} from "react";
import {
  AttachmentContext,
  AttachmentList,
  type AttachmentStore,
  CardFileOpen,
  createAttachmentStore,
  LINK_NOTE,
  type Opening,
} from "./Attachments";
import { columnLabel, isBoardCard, questionText } from "./board";
import { CardText, type ShownAs, ShownAsSwitch } from "./CardText";
import { othersCommentsOn } from "./seen";
import { useCardHeader } from "./useCardHeader";

/** Either card the board shows. */
export type DetailCard = KanbanCard | KanbanFreeCard;

/**
 * The most lines the answer box grows to; past them its text scrolls inside.
 * Any taller and the box crowds out the question it answers.
 */
export const ANSWER_MAX_LINES = 6;
/** About four lines of answer: the least a tight panel must leave the box. */
export const ANSWER_GROW_MIN_PX = 96;

/** What the way back to the board says, on its button and to a screen reader. */
export const BACK_TO_BOARD = "Back to board";

/** What a question asked in its card's own words says in its box. */
const ASKS_THE_CARD = "The card above is the question.";

/** The bar's Markdown keys over an answer box, in the order they show. */
const MARKDOWN_KEYS: readonly {
  mark: MarkdownMark;
  label: string;
  icon: IconSvgElement;
}[] = [
  { mark: "bold", label: "Bold", icon: TextBoldIcon },
  { mark: "italic", label: "Italic", icon: TextItalicIcon },
  { mark: "heading", label: "Heading", icon: HeadingIcon },
  { mark: "list", label: "List", icon: LeftToRightListBulletIcon },
  { mark: "checkbox", label: "Checkbox", icon: CheckListIcon },
  { mark: "code", label: "Code", icon: SourceCodeIcon },
  { mark: "link", label: "Link", icon: Link01Icon },
  { mark: "quote", label: "Quote", icon: QuoteDownIcon },
];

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

/**
 * The header's arrow: up folds the header, down opens it and keeps it open.
 * A press never takes focus, so an answer being typed keeps the keyboard.
 * Open, it sits in the header's top corner beside Back; folded, at the end
 * of its one line.
 */
function HeadToggle({
  folded,
  onToggle,
}: {
  folded: boolean;
  onToggle: () => void;
}): ReactElement {
  const name = folded ? "Show header" : "Hide header";
  // On a finger's lift, as the bar's keys are: iOS WebKit can hold the click
  // back, and the lift's own default, a press that moves focus, is stopped.
  const tap = useTap(onToggle);
  return (
    <Button
      type="button"
      variant="ghost"
      size="icon-touch"
      data-testid="kanban-card-head-toggle"
      data-card-head-toggle=""
      aria-label={name}
      title={name}
      onMouseDown={(e) => e.preventDefault()}
      {...tap}
      className={folded ? "shrink-0" : "absolute top-2 right-2"}
    >
      <HugeiconsIcon
        icon={folded ? ArrowDown01Icon : ArrowUp01Icon}
        aria-hidden="true"
        className="size-5"
      />
    </Button>
  );
}

/**
 * Makes the phone's back gesture go back to the board. Mounted only while a
 * card is shown, so it takes back exactly then, above every screen drawn
 * before the card opened. A card kept open behind another tab, as when one
 * of its files is open in front of it, takes none: back then returns to the
 * card, and the card stays open (DL-456 item 5).
 */
function BackToBoard({
  onBack,
  active,
}: {
  onBack: () => void;
  active: boolean;
}): null {
  useBack(onBack, active);
  return null;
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

/**
 * One answer, comment or outcome: its text, its files, who wrote it, and the
 * switch to its raw text.
 *
 * @param kind what it is, said with its switch: "answer", "comment"
 */
function Entry({
  entry,
  kind,
  under,
  fresh = false,
  linked = false,
}: {
  entry: KanbanEntry;
  kind: string;
  /** The level of the heading the entry is listed under. */
  under: HeadingLevel;
  /** Written by someone else while the card was open. */
  fresh?: boolean;
  /** The one a tapped push opened. */
  linked?: boolean;
}): ReactElement {
  const [shownAs, setShownAs] = useState<ShownAs>("rendered");
  return (
    <li
      data-entry-id={entry.id}
      data-entry-new={fresh || undefined}
      // Focus lands here from a tapped push or the "New comment" button.
      tabIndex={-1}
      className={`flex flex-col gap-1.5 rounded-md border px-2 py-1.5 focus-visible:outline-2 focus-visible:outline-ring ${
        fresh || linked ? "border-primary" : ""
      }`}
    >
      <CardText text={entry.body} shownAs={shownAs} under={under} />
      <AttachmentList attachments={entry.attachments} />
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
        <p className="text-xs text-muted-foreground">
          {fresh && (
            <>
              <span className="font-medium text-primary">New</span>
              {" · "}
            </>
          )}
          {entry.author}
        </p>
        <ShownAsSwitch
          shownAs={shownAs}
          onChange={setShownAs}
          of={`${kind} by ${entry.author}`}
        />
      </div>
    </li>
  );
}

/**
 * The card's heading levels: its title, a section, a question. Card text
 * names the one it sits under, so its own headings go below it.
 */
const TITLE_LEVEL = 2;
const SECTION_LEVEL = 3;
const QUESTION_LEVEL = 4;

/** A board card's own text, with the switch to its raw text under it. */
function CardBody({ text }: { text: string }): ReactElement {
  const [shownAs, setShownAs] = useState<ShownAs>("rendered");
  return (
    <div className="flex flex-col gap-1.5">
      <CardText text={text} shownAs={shownAs} under={TITLE_LEVEL} />
      <div className="flex justify-end">
        <ShownAsSwitch
          shownAs={shownAs}
          onChange={setShownAs}
          of="this card's text"
        />
      </div>
    </div>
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
  ofId,
  children,
}: {
  summary: string;
  /**
   * The element whose words are heard after the summary where several share
   * its words, so each names what it opens.
   */
  ofId?: string;
  children: ReactNode;
}): ReactElement {
  const summaryId = useId();
  return (
    <details className="group rounded-md">
      <summary
        // Named by its own words, then the named element's words as shown, so
        // rendered Markdown is heard, never its marks. No separator of our own:
        // WebKit joins the parts of a name with a space, and a hidden ": "
        // between them was heard as "question : …".
        aria-labelledby={
          ofId === undefined ? undefined : `${summaryId} ${ofId}`
        }
        className="cursor-pointer rounded-sm text-sm text-primary underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-ring"
      >
        <span id={summaryId}>{summary}</span>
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
  const [copied, setCopied] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  return (
    <>
      <Button
        type="button"
        variant="outline"
        size="touch"
        onClick={() => {
          const said = (why: string | null) => {
            setCopied(why === null);
            setRefused(why);
          };
          const done = navigator.clipboard?.writeText(text);
          if (done === undefined) said("this view has no clipboard");
          else
            done.then(
              () => said(null),
              (e: unknown) =>
                said(e instanceof Error ? e.message || e.name : String(e)),
            );
        }}
      >
        Copy my text
      </Button>
      {/* Always mounted: a live region inserted with its text is not announced. */}
      <span role="status" className="text-sm text-muted-foreground">
        {copied ? "Copied." : null}
      </span>
      {refused !== null && (
        <p role="alert" data-tone="error" className="text-sm text-destructive">
          Couldn't copy. Select the text and copy it. Reason: {refused}
        </p>
      )}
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
  headingId,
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
  /**
   * The question's heading, which names the box: its words as shown, so a
   * screen reader hears rendered Markdown, not its marks.
   */
  headingId: string;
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
  const form = useRef<HTMLFormElement | null>(null);
  const box = useRef<HTMLTextAreaElement | null>(null);
  // A keyboard shortcut is no use where there is no keyboard to press it on.
  const shortcutHint = !isPhoneBuild();
  const attachBox = useCallback(
    (el: HTMLTextAreaElement | null) => {
      box.current = el;
      setRef(boxRef, el);
    },
    [boxRef],
  );

  // The board keeps polling through a slow send, so the counts that matter are
  // the ones when the send gave up, not when it began.
  const countsNow = useRef({ reads, misses });
  countsNow.current = { reads, misses };
  // The question closing under a box being typed in puts its answer above the
  // box and pushes it down. On a phone with the keyboard up that leaves the
  // box, and the lines saying what became of its text, under the keyboard.
  // The reader's place is the box: it is kept in view, with what the form now
  // says and offers under it.
  const wasClosed = useRef(closed);
  const settling = useRef(false);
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
  }, [closed]);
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

  // A tap, the click WebKit may still send after it and the keyboard chord
  // can all land before the render that disables Send: the first one sends,
  // and the rest find it on its way.
  const inFlight = useRef(false);
  const submit = async (): Promise<void> => {
    if (inFlight.current || !sendable || closed) return;
    inFlight.current = true;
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
    } finally {
      inFlight.current = false;
    }
  };

  const onSubmit = (e: FormEvent): void => {
    e.preventDefault();
    void submit();
  };

  // On a finger's lift, not on the click after it: iOS WebKit can hold that
  // click back or never send it, and by then the press has moved focus off
  // the box, which takes the keyboard and the bar above it away under the
  // finger. A mouse, a key or a screen reader still sends with the click.
  const tap = useTap(() => void submit());
  const onSendClick = (e: MouseEvent<HTMLButtonElement>): void => {
    // The submit the click would also start is this same send.
    e.preventDefault();
    tap.onClick(e);
  };

  // The bar above the phone's keyboard helps write the answer's Markdown and
  // shows it as the card will (DL-497). It carries no Send: the form's own
  // is the card's one Send.
  const [previewing, setPreviewing] = useState(false);
  const preview = useRef<HTMLElement | null>(null);
  // Where focus goes once the render that shows it has landed.
  const focusNext = useRef<"preview" | "box" | null>(null);
  useLayoutEffect(() => {
    const next = focusNext.current;
    focusNext.current = null;
    if (next === "preview") preview.current?.focus();
    else if (next === "box" && box.current !== null)
      focusAnswerBox(box.current);
  });
  const switchTo = (next: "write" | "preview"): void => {
    focusNext.current = next === "preview" ? "preview" : "box";
    setPreviewing(next === "preview");
  };
  const mark = (m: MarkdownMark) => (): void => {
    if (box.current !== null) setText(applyMark(box.current, m));
  };
  const declareKeys = useKeyboardKeys(
    closed
      ? []
      : [
          {
            id: "write",
            label: "Write",
            pressed: !previewing,
            run: () => switchTo("write"),
          },
          {
            id: "preview",
            label: "Preview",
            title: "Preview your answer as the card will show it",
            pressed: previewing,
            disabled: sending,
            run: () => switchTo("preview"),
          },
          ...MARKDOWN_KEYS.map(({ mark: m, label, icon }) => ({
            id: m,
            label,
            icon,
            disabled: previewing || sending,
            run: mark(m),
          })),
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

  // In the flow under its question, never pinned over it: a box held in view
  // covers the very lines being read.
  return (
    <form
      ref={attachForm}
      onSubmit={onSubmit}
      data-testid="kanban-answer-form"
      className="flex flex-col gap-1.5 border-t pt-2"
    >
      <Label htmlFor={boxId}>Your answer</Label>
      <span id={`${boxId}-to`} hidden>
        Your answer to:
      </span>
      <Textarea
        id={boxId}
        ref={attachBox}
        aria-labelledby={`${boxId}-to ${headingId}`}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
        disabled={sending}
        aria-describedby={shortcutHint && !closed ? `${boxId}-hint` : undefined}
        // One line until there is more to say, so the question stays in view.
        maxLines={ANSWER_MAX_LINES}
        className="min-h-0"
        hidden={previewing}
      />
      {previewing && (
        // The posted card's own rendering of the same text (`Entry`), so it
        // shows nothing the card would not. It holds focus, and with it the
        // bar and its way back; focus going anywhere else is the reader done
        // with it, and the text comes back.
        <section
          ref={preview}
          aria-label="Preview of your answer"
          tabIndex={-1}
          data-keeps-keyboard-bar=""
          onBlur={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node | null))
              setPreviewing(false);
          }}
          className="max-h-60 overflow-y-auto rounded-md border px-3 py-2 focus-visible:outline-2 focus-visible:outline-ring"
        >
          {text.trim() === "" ? (
            <p className="text-muted-foreground">Nothing to preview yet.</p>
          ) : (
            <CardText text={text} shownAs="rendered" under={QUESTION_LEVEL} />
          )}
        </section>
      )}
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
            {!state.away && !state.unsure && (
              <p className="text-sm">Your text is kept.</p>
            )}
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
          <Button
            type="submit"
            disabled={!sendable}
            {...tap}
            onClick={onSendClick}
          >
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
 * Moves focus to the question or comment a tapped push named — a question's
 * answer box when it is open and the build focuses one unasked — and brings
 * it into view. `false` when the panel does not hold it.
 */
function focusLinkedQuestion(nodeId: string): boolean {
  const panel = document.querySelector('[data-testid="kanban-card-detail"]');
  const item =
    [
      ...(panel?.querySelectorAll<HTMLElement>("[data-question-id]") ?? []),
    ].find((el) => el.dataset.questionId === nodeId) ??
    entryIn(panel, nodeId) ??
    undefined;
  if (item === undefined) return false;
  const box = item.querySelector("textarea");
  if (box === null || !focusesBoxUnasked()) item.focus();
  else focusAnswerBox(box);
  item.scrollIntoView?.({ block: "center" });
  return true;
}

/** A field: a touch on one gives it focus, and the keyboard follows it. */
const FIELD =
  'input, textarea, select, [contenteditable]:not([contenteditable="false"])';

/**
 * Whether a touch at `target` leaves the keyboard up while an answer box in
 * `panel` is typed in (DL-495 item 6): one on the card's header, on the
 * answer's own form (its box and its Send), on another field, which takes
 * the keyboard over, or on the bar above the keyboard. Anywhere else, the
 * question's text above all, puts it away, as other apps do.
 */
export function keepsKeyboard(
  panel: HTMLElement,
  target: EventTarget | null,
): boolean {
  if (!(target instanceof Element)) return false;
  if (target.closest(KEYBOARD_BAR) !== null) return true;
  if (target.closest(FIELD) !== null) return true;
  if (!panel.contains(target)) return false;
  return (
    target.closest('[data-slot="card-header"]') !== null ||
    target.closest('[data-testid="kanban-answer-form"]') !== null
  );
}

/** The answer box being typed in, if one in `panel` has focus. */
function typingIn(panel: HTMLElement): HTMLTextAreaElement | null {
  const active = document.activeElement;
  return active instanceof HTMLTextAreaElement && panel.contains(active)
    ? active
    : null;
}

/** A press held this long is a hold, not a tap. */
export const HOLD_TO_SELECT_MS = 400;
/** A finger drifting further than this is a scroll, not a tap or a hold. */
const TAP_SLOP_PX = 10;

/**
 * On the phone, a tap anywhere but the header, the answer's form and the bar
 * above the keyboard puts the keyboard away (`keepsKeyboard`). WebKit leaves
 * the keyboard up after a tap on text that takes no focus, so the box is let
 * go here. A finger HELD on text lets it go too: iOS selects no text outside
 * a field that has focus, so with the box still focused a hold would select
 * nothing. A scroll is neither, and leaves the keyboard up for reading on.
 *
 * Watched on the whole page, in the capture phase, so a control that handles
 * its own touch is still a touch outside.
 */
function useTouchOutsidePutsKeyboardAway(panel: HTMLElement | null): void {
  useEffect(() => {
    if (panel === null || !isPhoneBuild()) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let from: { x: number; y: number } | null = null;
    const cancel = () => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      from = null;
    };
    const letGo = () => {
      cancel();
      typingIn(panel)?.blur();
    };
    const onStart = (e: TouchEvent) => {
      cancel();
      const touch = e.touches[0];
      if (e.touches.length !== 1 || touch === undefined) return;
      if (typingIn(panel) === null || keepsKeyboard(panel, e.target)) return;
      from = { x: touch.clientX, y: touch.clientY };
      timer = setTimeout(letGo, HOLD_TO_SELECT_MS);
    };
    const onMove = (e: TouchEvent) => {
      const touch = e.touches[0];
      if (from === null || touch === undefined) return;
      if (
        Math.hypot(touch.clientX - from.x, touch.clientY - from.y) > TAP_SLOP_PX
      )
        cancel();
    };
    // A lift where the finger went down is a tap.
    const onEnd = () => {
      if (from !== null) letGo();
    };
    const opts = { capture: true, passive: true } as const;
    document.addEventListener("touchstart", onStart, opts);
    document.addEventListener("touchmove", onMove, opts);
    document.addEventListener("touchend", onEnd, opts);
    document.addEventListener("touchcancel", cancel, opts);
    return () => {
      cancel();
      document.removeEventListener("touchstart", onStart, opts);
      document.removeEventListener("touchmove", onMove, opts);
      document.removeEventListener("touchend", onEnd, opts);
      document.removeEventListener("touchcancel", cancel, opts);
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

/** Whether two pieces of card text say the same thing, spacing aside. */
function sameWords(a: string | null, b: string | null): boolean {
  return a !== null && b !== null && a.trim() !== "" && a.trim() === b.trim();
}

/**
 * What of a question is drawn, given the card it is on (DL-521 item 11). An
 * agent often asks a card's one question in the card's own words; those are
 * already in the header and its Details, so they are not drawn a second time
 * around the answer box. `headline` is `null` when it is the card's title, and
 * the question is then named by that title.
 */
export function questionShown(
  question: KanbanQuestion,
  card: { title: string; body: string | null },
): { headline: string | null; detail: string | null } {
  const { headline, detail } = questionText(question);
  if (question.title === null && sameWords(question.body, card.body)) {
    return { headline: null, detail: null };
  }
  return {
    headline: sameWords(headline, card.title) ? null : headline,
    detail: sameWords(detail, card.body) ? null : detail,
  };
}

function QuestionItem({
  cardId,
  cardWords,
  cardTitleId,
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
  /** The card's title and body, which a question never repeats. */
  cardWords: { title: string; body: string | null };
  /** The card's title, which names a question asked in the card's words. */
  cardTitleId: string;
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
  const { headline, detail } = questionShown(question, cardWords);
  // One switch for the whole question: its first line and the rest of it.
  const [shownAs, setShownAs] = useState<ShownAs>("rendered");
  const switchToRaw = (
    <ShownAsSwitch
      shownAs={shownAs}
      onChange={setShownAs}
      of={`question by ${question.author}`}
    />
  );
  const ownHeadingId = useId();
  // A question in the card's own words is named by the card's title.
  const headingId = headline === null ? cardTitleId : ownHeadingId;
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
  // The answer takes the box's place, and a long one pushes the line saying
  // it was sent below what shows. That line is brought into view as the send
  // lands, once: a card opened again later is read from its top. A frame
  // later, after the header has come back over the body and the body has
  // been scrolled to keep its text in place (`useCardHeader`).
  const sentLine = useRef<HTMLParagraphElement | null>(null);
  const wasSent = useRef(sent !== null);
  useEffect(() => {
    const landed = sent !== null && !wasSent.current;
    wasSent.current = sent !== null;
    if (!landed) return;
    const frame = requestAnimationFrame(() =>
      sentLine.current?.scrollIntoView?.({ block: "nearest" }),
    );
    return () => cancelAnimationFrame(frame);
  }, [sent]);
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
      {headline !== null ? (
        <h4 id={headingId} className="text-base font-medium break-words">
          <CardText
            inline
            text={headline}
            shownAs={shownAs}
            under={QUESTION_LEVEL}
          />
        </h4>
      ) : (
        // Asked in the card's words, which the header already shows: the box
        // points there, so it never stands with no question, and copies none.
        <p className="text-base font-medium">{ASKS_THE_CARD}</p>
      )}
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
        <p className="text-xs text-muted-foreground">
          {open ? "Open" : "Answered"} · asked by {question.author}
        </p>
        {/* A question with more to it has its switch with that text, out of
            the room between the question and its answer box. One drawn in
            none of its own words has nothing to switch. */}
        {detail === null && headline !== null && switchToRaw}
      </div>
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
      {detail !== null && (
        <More summary="Show full question" ofId={headingId}>
          <div className="flex flex-col gap-1.5">
            <CardText text={detail} shownAs={shownAs} under={QUESTION_LEVEL} />
            <div className="flex justify-end">{switchToRaw}</div>
          </div>
        </More>
      )}
      <AttachmentList attachments={question.attachments} />
      {!open && (
        <ul aria-label="Answer" className="flex flex-col gap-1">
          {answers.map((a) => (
            <Entry key={a.id} entry={a} kind="answer" under={QUESTION_LEVEL} />
          ))}
        </ul>
      )}
      {/* Where the box was, so the eye that was on Send sees it went. The
          header's status line says it to a screen reader; this one is not
          a live region, so it is not heard twice. */}
      {sent !== null && (
        <p
          ref={sentLine}
          data-testid="kanban-answer-sent"
          className="flex items-center gap-1.5 text-sm font-medium"
        >
          <HugeiconsIcon
            icon={Tick02Icon}
            aria-hidden="true"
            className="size-4 shrink-0"
          />
          Sent. Your answer is on the board.
        </p>
      )}
      {/* One element for both states, so the box, its text, its focus and
          the keyboard under it all stay when the question closes. */}
      {(open || stranded) && (
        <AnswerForm
          cardId={cardId}
          question={question}
          headingId={headingId}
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
  kind,
  entries,
  empty,
  fresh = NONE_FRESH,
  linked = null,
}: {
  title: string;
  /** What one of them is called: "comment". */
  kind: string;
  entries: KanbanEntry[];
  empty: string | null;
  /** Those written by someone else while the card was open. */
  fresh?: ReadonlySet<string>;
  /** The one a tapped push opened. */
  linked?: string | null;
}): ReactElement | null {
  if (entries.length === 0 && empty === null) return null;
  return (
    <Section title={`${title} (${entries.length})`}>
      {entries.length === 0 ? (
        <p className="text-muted-foreground">{empty}</p>
      ) : (
        <ul className="flex flex-col gap-2">
          {entries.map((e) => (
            <Entry
              key={e.id}
              entry={e}
              kind={kind}
              under={SECTION_LEVEL}
              fresh={fresh.has(e.id)}
              linked={e.id === linked}
            />
          ))}
        </ul>
      )}
    </Section>
  );
}

const NONE_FRESH: ReadonlySet<string> = new Set();

/** Within this many pixels of the end, the reader is reading the newest. */
const NEAR_END_PX = 48;

function nearEnd(scroller: HTMLElement): boolean {
  return (
    scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight <=
    NEAR_END_PX
  );
}

/** A thread entry on the open card, by its node id. */
function entryIn(panel: Element | null, id: string): HTMLElement | null {
  return (
    [...(panel?.querySelectorAll<HTMLElement>("[data-entry-id]") ?? [])].find(
      (el) => el.dataset.entryId === id,
    ) ?? null
  );
}

/** What has come in on the open card since it opened. */
type Arrivals = {
  cardId: string;
  /** Comments others wrote while it was open, each marked new. */
  fresh: ReadonlySet<string>;
  /** The newest, offered with a button while the reader is higher up. */
  waiting: string | null;
};

/**
 * The comments someone else writes while a card is open, from one board read
 * to the next. Each is marked new, and `say` is told who wrote the newest. A
 * reader at the end of the card, where the newest shows, is taken to it; one
 * reading higher up is offered a button, so nothing moves under them. His own
 * comments are never news.
 */
function useArrivingComments(
  card: DetailCard | null,
  scroller: HTMLElement | null,
  say: (cardId: string, text: string) => void,
): {
  fresh: ReadonlySet<string>;
  waiting: string | null;
  goToWaiting: () => void;
  onScroll: () => void;
} {
  const [arrivals, setArrivals] = useState<Arrivals | null>(null);
  const known = useRef<{ cardId: string; ids: Set<string> } | null>(null);
  // Measured after every render and every scroll, so a new comment is judged
  // by where the reader was before it came.
  const atEnd = useRef(true);
  const cardId = card?.id ?? null;
  const othersIds = card === null ? [] : othersCommentsOn(card);
  const othersKey = othersIds.join("\n");
  // biome-ignore lint/correctness/useExhaustiveDependencies: `othersKey` stands for the ids; a re-read with the same comments changes nothing.
  useLayoutEffect(() => {
    if (cardId === null) {
      known.current = null;
      return;
    }
    if (known.current?.cardId !== cardId) {
      known.current = { cardId, ids: new Set(othersIds) };
      return;
    }
    const seen = known.current.ids;
    const came = othersIds.filter((id) => !seen.has(id));
    if (came.length === 0) return;
    for (const id of came) seen.add(id);
    const newest = came[came.length - 1];
    const author =
      card?.comments.find((c) => c.id === newest)?.author ?? "someone";
    const follow = atEnd.current;
    setArrivals((was) => {
      const prior = was?.cardId === cardId ? was.fresh : NONE_FRESH;
      return {
        cardId,
        fresh: new Set([...prior, ...came]),
        waiting: follow ? null : newest,
      };
    });
    say(cardId, `New comment from ${author}.`);
    if (follow)
      entryIn(scroller, newest)?.scrollIntoView?.({ block: "nearest" });
  }, [cardId, othersKey, scroller]);
  useLayoutEffect(() => {
    if (scroller !== null) atEnd.current = nearEnd(scroller);
  });
  const mine =
    arrivals !== null && arrivals.cardId === cardId ? arrivals : null;
  const clearWaiting = () =>
    setArrivals((was) => (was === null ? was : { ...was, waiting: null }));
  // Focus moves once the button is gone: the button held it, and taking a
  // focused element off the page drops focus to the page itself.
  const [landing, setLanding] = useState<string | null>(null);
  useLayoutEffect(() => {
    if (landing === null) return;
    const el = entryIn(scroller, landing);
    el?.scrollIntoView?.({ block: "center" });
    el?.focus({ preventScroll: true });
    setLanding(null);
  }, [landing, scroller]);
  return {
    fresh: mine?.fresh ?? NONE_FRESH,
    waiting: mine?.waiting ?? null,
    goToWaiting: () => {
      const waiting = mine?.waiting ?? null;
      if (waiting === null) return;
      setLanding(waiting);
      clearWaiting();
    },
    onScroll: () => {
      if (scroller === null) return;
      atEnd.current = nearEnd(scroller);
      if (atEnd.current && mine?.waiting != null) clearWaiting();
    },
  };
}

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

/** A change of state the card actions control makes. */
type CardAction = "move" | "archive" | "delete";

/** What the card actions control says, idle and while each change is on its way. */
const ACTIONS_LABELS: readonly [CardAction | null, string][] = [
  [null, "Card actions"],
  ["move", "Moving…"],
  ["archive", "Archiving…"],
  ["delete", "Deleting…"],
];

/** Why the last change of state was refused, in the desktop's words. */
interface ActionFailure {
  what: CardAction;
  message: string;
}

/**
 * A refused change of state, under the card's status line with the server's
 * reason, until dismissed or the next change is asked for.
 */
function ActionRefused({
  failure,
  onDismiss,
}: {
  failure: ActionFailure;
  onDismiss: () => void;
}): ReactElement {
  return (
    <Alert
      variant="destructive"
      data-tone="error"
      data-testid="kanban-card-actions-error"
      className="flex items-start gap-2"
    >
      <div className="min-w-0 flex-1">
        <AlertTitle>{REFUSED[failure.what]}</AlertTitle>
        <AlertDescription>{refusalReason(failure.message)}</AlertDescription>
      </div>
      <Button
        type="button"
        variant="ghost"
        size="icon-touch"
        aria-label="Dismiss this error"
        onClick={onDismiss}
      >
        <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
      </Button>
    </Alert>
  );
}

/** What each action is called when it is refused. */
const REFUSED: Record<CardAction, string> = {
  move: "Move refused",
  archive: "Archive refused",
  delete: "Delete refused",
};

/** The declared columns in declared order. */
function ordered(columns: readonly KanbanColumn[]): KanbanColumn[] {
  return [...columns].sort((a, b) => a.position - b.position);
}

/**
 * The one control that changes a board card's state (DL-434 item 2): move one
 * column left or right, move to any declared column, archive, delete. There
 * is no lone Archive or Delete button. Archive and delete each ask first
 * (DL-432 item 2), with Cancel holding focus, so Enter alone never acts.
 *
 * Each question is asked about the card as it stood when it was asked, and
 * the change names that card version, so a change made since refuses it
 * rather than going unseen. A refusal is told up (`onFailed`), to be shown
 * under the card's status line.
 */
function CardActions({
  card,
  columns,
  client,
  onMoved,
  onArchived,
  onDeleted,
  onTakingOff,
  onFailed,
}: {
  card: KanbanFreeCard;
  columns: readonly KanbanColumn[];
  client: HyllaClient;
  /** The card moved; `outcome` is how the desktop left it. */
  onMoved: (outcome: CardChangeOutcome) => void;
  onArchived: (title: string) => void;
  onDeleted: (title: string) => void;
  /** Told while this reader's own archive or delete is on its way. */
  onTakingOff: (underway: boolean) => void;
  /** Told why a change was refused, and `null` as the next one is asked for. */
  onFailed: (failure: ActionFailure | null) => void;
}): ReactElement {
  const [working, setWorking] = useState<CardAction | null>(null);
  const [asking, setAsking] = useState<{
    what: "archive" | "delete";
    card: KanbanFreeCard;
  } | null>(null);
  const [picking, setPicking] = useState(false);
  const trigger = useRef<HTMLButtonElement | null>(null);
  const busy = working !== null;
  const declared = ordered(columns);
  const at = declared.findIndex((c) => c.name === card.column);
  const left = at > 0 ? declared[at - 1] : null;
  const right = at >= 0 && at < declared.length - 1 ? declared[at + 1] : null;
  const label = (c: KanbanColumn) => columnLabel(columns, c.name);

  const run = async (
    what: CardAction,
    act: () => Promise<void>,
  ): Promise<void> => {
    setWorking(what);
    onFailed(null);
    if (what !== "move") onTakingOff(true);
    try {
      await act();
    } catch (err) {
      if (what !== "move") onTakingOff(false);
      onFailed({
        what,
        message: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setWorking(null);
    }
  };
  const move = (column: string) =>
    void run("move", async () => {
      onMoved(await client.kanbanCardMove(card.id, card.version, column));
    });
  const confirm = (what: "archive" | "delete", shown: KanbanFreeCard) =>
    void run(what, async () => {
      if (what === "archive") {
        await client.kanbanCardArchive(shown.id, shown.version);
        onArchived(shown.title);
      } else {
        await client.kanbanCardDelete(
          shown.id,
          shown.version,
          threadIds(shown),
        );
        onDeleted(shown.title);
      }
    });

  const shown = asking?.card ?? card;
  return (
    <>
      {/* Not modal: the question it opens takes focus from it cleanly. */}
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button
            ref={trigger}
            variant="outline"
            size="touch"
            disabled={busy}
            data-testid="kanban-card-actions"
          >
            <HugeiconsIcon icon={MoreHorizontalIcon} aria-hidden="true" />
            {/* Every label laid out in one cell and only the current one
                seen, so the button never changes size. The menu is anchored
                to it and still closing as a change starts and ends; the
                menu's own resize observer renders whatever is pending, so a
                quick change resized the button twice in one resize pass,
                which the engine reports as a "ResizeObserver loop" error. */}
            <span
              data-card-actions-label=""
              className="grid justify-items-start"
            >
              {ACTIONS_LABELS.map(([what, text]) => (
                <span
                  key={text}
                  className={
                    what === working
                      ? "col-start-1 row-start-1"
                      : "invisible col-start-1 row-start-1"
                  }
                  aria-hidden={what === working ? undefined : true}
                >
                  {text}
                </span>
              ))}
            </span>
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align="end"
          className="w-auto min-w-56"
          data-testid="kanban-card-actions-menu"
        >
          <DropdownMenuItem
            disabled={left === null}
            onSelect={() => left !== null && move(left.name)}
          >
            <HugeiconsIcon icon={MoveLeftIcon} aria-hidden="true" />
            {left === null ? "Move left" : `Move left to ${label(left)}`}
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={right === null}
            onSelect={() => right !== null && move(right.name)}
          >
            <HugeiconsIcon icon={MoveRightIcon} aria-hidden="true" />
            {right === null ? "Move right" : `Move right to ${label(right)}`}
          </DropdownMenuItem>
          {/* Every declared column, in a window of its own: listed in the
              menu or beside it, they run off a phone's screen. */}
          <DropdownMenuItem
            disabled={declared.length === 0}
            onSelect={() => setPicking(true)}
          >
            <HugeiconsIcon icon={MoveToIcon} aria-hidden="true" />
            Move to…
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            onSelect={() => setAsking({ what: "archive", card })}
          >
            <HugeiconsIcon icon={Archive02Icon} aria-hidden="true" />
            Archive…
          </DropdownMenuItem>
          <DropdownMenuItem
            variant="destructive"
            onSelect={() => setAsking({ what: "delete", card })}
          >
            <HugeiconsIcon icon={Delete02Icon} aria-hidden="true" />
            Delete…
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <Dialog open={picking} onOpenChange={setPicking}>
        <DialogContent
          data-testid="kanban-card-move-to"
          // Only the list scrolls, and it can take focus to scroll.
          className="flex max-h-[92vh] flex-col overflow-hidden max-sm:max-w-[calc(100%-1rem)] max-sm:px-3"
          onCloseAutoFocus={(e) => {
            if (trigger.current?.isConnected) {
              e.preventDefault();
              trigger.current.focus();
            }
          }}
        >
          <DialogHeader className="shrink-0 pr-10">
            <DialogTitle className="break-words">
              Move “{card.title}” to
            </DialogTitle>
            <DialogDescription>
              It is in {columnLabel(columns, card.column)} now.
            </DialogDescription>
          </DialogHeader>
          <ul
            aria-label="Columns"
            className="flex min-h-0 flex-col gap-1 overflow-y-auto"
          >
            {declared.map((c) => {
              const here = c.name === card.column;
              return (
                <li key={c.name}>
                  <Button
                    type="button"
                    variant={here ? "secondary" : "ghost"}
                    size="touch"
                    disabled={here}
                    aria-current={here ? "true" : undefined}
                    data-move-column={c.name}
                    className="w-full justify-start"
                    onClick={() => {
                      setPicking(false);
                      move(c.name);
                    }}
                  >
                    {here && (
                      <HugeiconsIcon icon={Tick02Icon} aria-hidden="true" />
                    )}
                    {label(c)}
                  </Button>
                </li>
              );
            })}
          </ul>
        </DialogContent>
      </Dialog>
      <AlertDialog
        open={asking !== null}
        onOpenChange={(open) => !open && setAsking(null)}
      >
        <AlertDialogContent
          data-readable=""
          data-testid={`kanban-card-${asking?.what ?? "ask"}-ask`}
          onOpenAutoFocus={(e) => {
            // Land on Cancel: archive and delete must be a deliberate move.
            e.preventDefault();
            const cancel = (
              e.currentTarget as HTMLElement
            ).querySelector<HTMLElement>("[data-ask-cancel]");
            if (cancel !== null) focusWithRing(cancel);
          }}
          onCloseAutoFocus={(e) => {
            // The menu item that asked is gone; its control is where the
            // reader was.
            if (trigger.current?.isConnected) {
              e.preventDefault();
              trigger.current.focus();
            }
          }}
        >
          <AlertDialogHeader>
            <AlertDialogTitle className="break-words">
              {asking?.what === "delete"
                ? `Delete “${shown.title}”?`
                : `Archive “${shown.title}”?`}
            </AlertDialogTitle>
            {/* Full width: the header grid otherwise shrinks it to its
                longest word run and wraps each short line. */}
            <AlertDialogDescription className="w-full">
              {asking?.what === "delete" ? (
                <>
                  You lose the card.
                  <br />
                  {DELETE_TAKES}
                  <br />
                  {threadSummary(shown)}
                  <br />
                  This can't be undone.
                </>
              ) : (
                <>
                  It leaves the board.
                  <br />
                  Nothing on it is deleted.
                </>
              )}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {/* Stacked, as on a phone, Cancel is last: nearest the thumb,
              where iOS puts it, and the filled, heavier one of the two. The
              action is outlined above it, so the button the eye lands on
              first is never the one that acts. The wider gap keeps a thumb
              that falls short of Cancel off it. */}
          <AlertDialogFooter className="gap-4 sm:gap-2">
            <AlertDialogCancel
              data-ask-cancel
              variant="default"
              size="touch"
              className="font-semibold"
            >
              Cancel
            </AlertDialogCancel>
            <AlertDialogAction
              variant="outline"
              size="touch"
              className={asking?.what === "delete" ? "text-destructive" : ""}
              onClick={() => {
                if (asking !== null) confirm(asking.what, asking.card);
              }}
            >
              {asking?.what === "delete" ? "Delete card" : "Archive card"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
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
        data-readable=""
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
            {BACK_TO_BOARD}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

/**
 * Fills the box it is placed in: the board's own area, which the board gives
 * up while a card is shown. Renders nothing while no card is.
 *
 * @param card the card shown; `null` shows none
 * @param gone the card left the board while open: archived or deleted by
 *   someone else. It stays on screen as it last was, and says so.
 * @param onClose the developer went back to the board (Back, Escape, or the
 *   phone's back gesture)
 * @param onAnswered an answer was accepted, so the board is stale
 * @param onDeleted a board card was deleted; receives its title
 * @param onArchived a board card was archived; receives its title
 * @param onMoved a board card moved to another column, so the board is stale
 * @param onOpenFile opens a file where every file opens (DL-456), with how
 *   to read its bytes by its attachment id; absent where the board runs alone
 * @param shown whether the card is on screen now, so back is the card's to
 *   take; a card kept behind a file opened from it is not
 * @param onStale an answer failed or went unanswered, so the board may be stale
 * @param reads board reads landed so far; a send that got no reply waits for the next
 * @param misses board reads failed with the link up; one after a send that got no
 *   reply ends the wait, since the board may not be readable again soon
 * @param boardError why the last board read failed, shown when the wait ends on it
 * @param focusQuestionId the question a tapped push opened; focus lands on it
 */
export function KanbanCardDetail({
  card,
  gone = false,
  client,
  onClose,
  onAnswered,
  onDeleted,
  onArchived,
  onMoved,
  onOpenFile,
  shown = true,
  onStale,
  reads = 0,
  misses = 0,
  boardError = null,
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
  onArchived: (title: string) => void;
  onMoved: () => void;
  onOpenFile?: (path: string, linked: LinkedFile) => void;
  shown?: boolean;
  onStale?: () => void;
  reads?: number;
  misses?: number;
  boardError?: string | null;
  focusQuestionId?: string | null;
}): ReactElement | null {
  const firstBox = useRef<HTMLTextAreaElement>(null);
  const statusRef = useRef<HTMLParagraphElement>(null);
  const titleId = useId();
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
  const [opening, setOpening] = useState<Opening | null>(null);
  // Counts the person's answers to "trust this file?" while the card is open.
  const [answers, setAnswers] = useState(0);
  useEffect(() => {
    setOpening(null);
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

  // This reader's own archive or delete takes the card off the board too, a
  // moment before the panel closes on it; that is not someone else's doing.
  const [takingOff, setTakingOff] = useState(false);
  const left = gone && !takingOff;
  // The card the reader chose to keep open after being told it is gone.
  const [keptId, setKeptId] = useState<string | null>(null);
  // Why the last change of state the reader asked for was refused.
  const [actionFailure, setActionFailure] = useState<ActionFailure | null>(
    null,
  );
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new card starts untold.
  useEffect(() => {
    setKeptId(null);
    setTakingOff(false);
    setActionFailure(null);
  }, [cardId]);
  // A move the desktop answered, shown until the board's next read holds it:
  // the card as the move left it, so its status and a second move are right.
  const [moved, setMoved] = useState<{
    from: string;
    outcome: CardChangeOutcome;
  } | null>(null);
  const shownCard: DetailCard | null =
    card !== null &&
    isBoardCard(card) &&
    moved !== null &&
    moved.outcome.card_id === card.id &&
    moved.from === card.version
      ? {
          ...card,
          version: moved.outcome.version,
          column: moved.outcome.column,
        }
      : card;
  // Keyed to the version the board showed, so the board's next read, which
  // holds the move, replaces it.
  const afterMove = (outcome: CardChangeOutcome): void => {
    if (card === null || !isBoardCard(card)) return;
    setMoved({ from: card.version, outcome });
    setSaved({
      cardId: card.id,
      text: `Moved to ${columnLabel(columns, outcome.column)}.`,
    });
    onMoved();
  };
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
  const [cardBody, setCardBody] = useState<HTMLDivElement | null>(null);
  // Said on the card's status line, as its other news is.
  const arriving = useArrivingComments(card, cardBody, (cardId, text) =>
    setSaved({ cardId, text }),
  );
  const head = useCardHeader(panel, cardId);
  useTouchOutsidePutsKeyboardAway(panel);
  useLayoutEffect(() => {
    if (panel !== null) markTightPanel(panel);
  });
  useEffect(() => {
    if (panel === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => markTightPanel(panel));
    observer.observe(panel);
    return () => observer.disconnect();
  }, [panel]);

  // Where focus lands as a card opens: the question a tapped push named;
  // else an open question's box, where a box is focused unasked, since that
  // question is why the developer is here; else the card itself, never
  // whichever control comes first. Once per card shown: a re-read of the same
  // card leaves focus where the reader put it.
  const focusedFor = useRef<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: lands once per card; `focusQuestionId` is read as it was then.
  useEffect(() => {
    if (panel === null || cardId === null) {
      focusedFor.current = null;
      return;
    }
    if (focusedFor.current === cardId) return;
    focusedFor.current = cardId;
    if (focusQuestionId !== null && focusLinkedQuestion(focusQuestionId)) {
      return;
    }
    if (firstBox.current !== null && focusesBoxUnasked()) {
      focusAnswerBox(firstBox.current);
      return;
    }
    panel.focus({ preventScroll: true });
  }, [panel, cardId]);

  if (card === null) return null;
  const title = isBoardCard(card) ? card.title : card.step_key;
  return (
    <AttachmentContext.Provider
      value={{
        store,
        open: (attachment, opener) => setOpening({ attachment, opener }),
        answers,
        answered: () => setAnswers((n) => n + 1),
      }}
    >
      <section
        ref={setPanel}
        tabIndex={-1}
        aria-labelledby={titleId}
        data-testid="kanban-card-detail"
        data-card-id={card.id}
        data-card-kind={board ? "board" : "step"}
        // Gives way to the answer where the keyboard leaves too little
        // room for both (`phoneInputs.css`).
        data-card-panel=""
        // Everything a card says can be selected and copied
        // (`globals.css`); its controls still only press.
        data-readable=""
        data-card-head={head.hidden ? "hidden" : "shown"}
        // Only the body scrolls: with the keyboard up the card is short, and
        // a scrolling header slides the title and Back out of reach.
        className="relative flex min-h-0 flex-1 flex-col rounded-lg border bg-card text-sm text-card-foreground outline-none focus-visible:outline-2 focus-visible:outline-ring"
        onKeyDown={(e) => {
          // A dialog opened from the card (a file, a delete) is drawn
          // elsewhere in the page but still hands its keys up here: its own
          // Escape is its own.
          if (
            e.key !== "Escape" ||
            e.defaultPrevented ||
            e.nativeEvent.isComposing ||
            !(e.target instanceof Node) ||
            !e.currentTarget.contains(e.target)
          )
            return;
          e.preventDefault();
          onClose();
        }}
        onMouseDown={(e) => {
          // WebKit's press after a tap on the header would move focus to the
          // panel, which takes focus itself, and put the keyboard away. The
          // header is where the keyboard stays up (DL-495 item 6).
          if (
            isPhoneBuild() &&
            e.target instanceof Element &&
            e.target.closest('[data-slot="card-header"]') !== null &&
            typingIn(e.currentTarget) !== null
          )
            e.preventDefault();
        }}
      >
        <BackToBoard onBack={onClose} active={shown} />
        {/* One element, open or folded (DL-495 item 6). Folded, it is one
            line: the title and the arrow that opens it. Back, the column and
            the status line take no room and are not drawn, and are still
            read out; focus on Back opens it. */}
        <div
          data-slot="card-header"
          className={
            head.hidden
              ? "flex min-h-[44px] shrink-0 items-center gap-2 border-b pl-4 pr-1"
              : "relative flex flex-col gap-1.5 p-4"
          }
        >
          {/* Back, and on a board card the one control that changes its
              state (DL-434 item 2), share the top row: the header is no
              taller for it, and the arrow keeps its corner. */}
          <div
            data-card-head-top=""
            className={
              head.hidden
                ? undefined
                : "flex flex-wrap items-center gap-2 pr-12"
            }
            // Inline, so no stylesheet outranks it.
            style={head.hidden ? HEADER_AWAY : undefined}
          >
            <Button
              variant="outline"
              size={isPhoneBuild() ? "touch" : "default"}
              onClick={onClose}
              data-testid="kanban-card-back"
            >
              <HugeiconsIcon icon={ArrowLeft01Icon} aria-hidden="true" />
              {BACK_TO_BOARD}
            </Button>
            {/* Only a board card changes state here; a run's card is its
                run's projection. It stays while an answer is typed: with the
                keyboard leaving little room it keeps Back's row by showing
                its mark alone (`phoneInputs.css`). */}
            {shownCard !== null && isBoardCard(shownCard) && (
              <span data-card-actions="" className="contents">
                <CardActions
                  key={shownCard.id}
                  card={shownCard}
                  columns={columns}
                  client={client}
                  onMoved={afterMove}
                  onArchived={onArchived}
                  onDeleted={onDeleted}
                  onTakingOff={setTakingOff}
                  onFailed={setActionFailure}
                />
              </span>
            )}
          </div>
          <h2
            id={titleId}
            data-slot="card-title"
            className={
              head.hidden
                ? "min-w-0 flex-1 truncate text-sm font-medium text-foreground"
                : isBoardCard(card)
                  ? "text-lg font-medium break-words text-foreground"
                  : "text-base font-medium text-foreground"
            }
          >
            {title}
          </h2>
          <HeadToggle
            folded={head.hidden}
            onToggle={head.hidden ? head.show : head.hide}
          />
          {shownCard !== null && isBoardCard(shownCard) ? (
            <div
              data-card-head-extra=""
              className="flex flex-col gap-2"
              style={head.hidden ? HEADER_AWAY : undefined}
            >
              <p
                data-slot="card-description"
                className="text-muted-foreground [overflow-wrap:anywhere]"
              >
                In {columnLabel(columns, shownCard.column)}
                {shownCard.branch !== null && <> · branch {shownCard.branch}</>}
              </p>
              {actionFailure !== null && (
                <ActionRefused
                  failure={actionFailure}
                  onDismiss={() => setActionFailure(null)}
                />
              )}
            </div>
          ) : isBoardCard(card) ? null : (
            <p
              data-slot="card-description"
              className="text-muted-foreground"
              style={head.hidden ? HEADER_AWAY : undefined}
            >
              Run {card.run_id} · {columnLabel(columns, card.column)}
            </p>
          )}
          {/* Always mounted: a live region inserted with its text is not announced. */}
          <p
            ref={statusRef}
            role="status"
            tabIndex={-1}
            data-testid="kanban-answer-status"
            className="text-sm font-medium text-foreground focus-visible:outline-2 focus-visible:outline-ring"
            style={head.hidden ? HEADER_AWAY : undefined}
          >
            {savedText}
          </p>
        </div>
        <div
          ref={setCardBody}
          onScroll={arriving.onScroll}
          data-testid="kanban-card-body"
          // No bottom padding: a pinned answer box sticks to the padding's
          // edge, which would leave the question showing below it. The
          // spacer at the end gives the same room.
          // With the header away the first line would touch the top edge.
          // Positioned, so what is placed out of sight inside it (a switch's
          // hidden legend) is held by its scroll: placed against the card, a
          // legend far down a long question made the board page scroll too,
          // and the keyboard's reveal could scroll the card off the strip.
          className={`relative flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-4 ${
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
                    <br />A deleted card refuses it, and your text stays here.
                  </>
                )}
              </AlertDescription>
            </Alert>
          )}
          {isBoardCard(card) && card.body.trim() !== "" && (
            <More summary="About this card">
              <CardBody key={card.id} text={card.body} />
            </More>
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
                    cardWords={{
                      title,
                      body: isBoardCard(card) ? card.body : null,
                    }}
                    cardTitleId={titleId}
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
            kind="comment"
            entries={card.comments}
            empty={board ? null : "No comments."}
            fresh={arriving.fresh}
            linked={focusQuestionId}
          />
          <Entries
            title="Outcome"
            kind="outcome"
            entries={card.outcomes}
            empty={board ? null : "No outcome yet."}
          />
          {arriving.waiting !== null && (
            // Held at the bottom of what shows while the reader is higher
            // up, so the comment below is one press away.
            <div className="pointer-events-none sticky bottom-2 z-10 flex shrink-0 justify-center">
              <Button
                variant="default"
                size={isPhoneBuild() ? "touch" : "sm"}
                className="pointer-events-auto shadow-md"
                onClick={arriving.goToWaiting}
              >
                New comment
                <span aria-hidden="true"> ↓</span>
              </Button>
            </div>
          )}
          <div aria-hidden className="h-2 shrink-0" />
        </div>
        <CardFileOpen
          opening={opening}
          onOpenFile={
            onOpenFile &&
            ((path, a) =>
              // By id, over this card's client: the phone has no path to a
              // desktop file, and both devices then read it the same way.
              onOpenFile(path, {
                mediaType: a.media_type,
                read: () => client.attachmentRead(a.attachment_id, a.size),
              }))
          }
          onDone={() => setOpening(null)}
        />
        <CardGone
          card={card}
          open={left && keptId !== card.id}
          onKeep={() => setKeptId(card.id)}
          onClose={onClose}
        />
      </section>
    </AttachmentContext.Provider>
  );
}
