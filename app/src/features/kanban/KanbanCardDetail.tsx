/**
 * One card's thread, shown in the board's own area in place of the columns
 * (DL-460). The thread is comments (DL-546 item 2): an agent's question is a
 * comment that asks, the replies that close it sit under it as comments, then
 * the other comments, then any outcome. Back, Escape, or the phone's back
 * gesture returns to the board. Nothing is drawn over the board, so nothing on
 * screen jumps or changes size. A board card can also be deleted, after one
 * confirming question.
 *
 * The person writes in ONE box, pinned under the thread so what they type
 * stays in view as the thread scrolls. It starts as one line, grows with the
 * text to `COMPOSER_MAX_LINES`, then scrolls inside, and folds away with the
 * one fold arrow. It writes a comment, or a reply to the question picked with
 * that question's Reply; a card opens replying to its first open question.
 * A reply closes its question and a comment does not (DL-534 item 6). The
 * stored kind stays `answer`; the app says "Reply".
 *
 * Two card shapes share it. A run's step card is headed by its step key, and
 * a reply resumes the run waiting at its gate, so the call holds until that
 * run stops. A board card is tied to no run: it is headed by its title, and a
 * reply is only recorded. Either way the board then re-reads the work graph.
 *
 * Each question leads with one line; the full text is on request, so a long
 * question never lands on the reader first (Rule Zero). The header
 * gives its room to the thread while a reply is typed on a phone
 * (`useCardHeader`).
 *
 * ERROR SURFACE: a refused reply renders `[role="alert"]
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
import { BackArrow } from "@/components/ui/back-arrow";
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
import { Fold, FoldBar } from "@/components/ui/fold-bar";
import { More } from "@/components/ui/fold-more";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { useAttachmentPlace } from "@/features/attachments/AddFiles";
import { useBack } from "@/lib/back";
import {
  clearFieldDraft,
  fieldDraftKey,
  readFieldDraft,
  readFieldDraftsUnder,
  useFieldDraft,
} from "@/lib/fieldDraft";
import {
  type CardAnswerOutcome,
  type CardChangeOutcome,
  type CardDecision,
  type HyllaClient,
  HyllaClientError,
  type KanbanAttachment,
  type KanbanCard,
  type KanbanColumn,
  type KanbanEntry,
  type KanbanFreeCard,
  type KanbanLink,
  type KanbanQuestion,
  type KanbanTag,
  type SavedAttachment,
} from "@/lib/hylla";
import { requestQuestion } from "@/lib/questionLink";
import { linkRemoved, onLinkRemoved } from "@/lib/remote/linkStatus";
import { useWorkingFolder } from "@/lib/workingFolder";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { KEYBOARD_BAR } from "@/mobile/KeyboardKeysBar";
import {
  linkedFile as fileLinkedAt,
  filesOfCard,
  type LinkedFile,
  linkFile,
} from "@/modules/editor/lib/linkedFiles";
import type { LinkPreview as LinkPreviewOpen } from "@/modules/markdown/linkSpace";
import type { HeadingLevel } from "@/modules/markdown/MarkdownText";
import { plainWords } from "@/modules/markdown/plainWords";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useTap } from "@/modules/terminal/lib/useTap";
import {
  Archive02Icon,
  Cancel01Icon,
  Delete02Icon,
  HierarchySquare02Icon,
  MoreHorizontalIcon,
  MoveLeftIcon,
  MoveRightIcon,
  MoveToIcon,
  PinIcon,
  PinOffIcon,
  Tick02Icon,
  Unlink02Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  type Ref,
  type RefObject,
  useEffect,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { flushSync } from "react-dom";
import { toast } from "sonner";
import {
  AttachmentContext,
  type AttachmentHost,
  AttachmentList,
  type AttachmentStore,
  CardFileOpen,
  createAttachmentStore,
  LINK_NOTE,
  type Opening,
} from "./Attachments";
import {
  cardAttachments,
  childCounts,
  columnLabel,
  isBoardCard,
  linkTargetWhat,
  questionText,
} from "./board";
import { useBoardDraft } from "./boardDraft";
import {
  DraftClashNotice,
  DraftNotKeptNotice,
  DraftUnreachedNotice,
  notKept,
} from "./boardDraftNotices";
import { BoardNamesContext } from "./boardNames";
import { CardBreadcrumb } from "./CardBreadcrumb";
import { CardEditText } from "./CardEditText";
import { colourStyle, StateChip, stateColour } from "./CardHeader";
import { CardRecipients } from "./CardRecipients";
import {
  CardText,
  LinkOpenerContext,
  LinkPreviewerContext,
  rendersDifferently,
  type ShownAs,
  ShownAsSwitch,
} from "./CardText";
import {
  COMPOSER,
  COMPOSER_MAX_LINES,
  Composer,
  focusComposerBox,
  namesInWords,
  type SendFailure,
  SendRefused,
  sendFailure,
} from "./Composer";
import { CopyText } from "./CopyText";
import { everyFile, filesAsListed } from "./cardFiles";
import { DeliveryLine } from "./Delivery";
import { EntryDetails } from "./EntryDetails";
import { detailsWhat } from "./itemDetails";
import { useKeptLinks } from "./keptLinks";
import {
  answerToKey,
  commentToKey,
  type KeptRecipients,
  keepRecipients,
  readKept,
} from "./keptRecipients";
import {
  type LinkedFileOpening,
  type LinkedLines,
  LinkFullView,
  LinkPreview,
} from "./LinkedFile";
import { linksInText } from "./LinkPicker";
import {
  LinkRow,
  LinkRowContext,
  type LinkRowHost,
  useLinkStatus,
} from "./LinkRow";
import { BOARD_DOWN, FEED_DOWN, LoadError } from "./LoadError";
import {
  DesktopMarkupSheet,
  DesktopMarkupStatus,
  useDesktopMarkup,
} from "./markup/DesktopMarkup";
import { useMarkupStore } from "./markup/markupStore";
import {
  MarkupStatus,
  PhoneMarkupSheet,
  UnsentMarkup,
} from "./markup/PhoneMarkupViews";
import { canMarkUp } from "./markup/phoneMarkup";
import {
  type Aliases,
  cardRecipients,
  currentName,
  defaultRecipients,
  keptOnCard,
  lastRecipientsChange,
  nextAfterSend,
  recipientChoices,
  replyRecipients,
  respondAllDiffers,
  respondAllTo,
  respondTo,
  sentTo,
} from "./recipients";
import {
  decidedAs,
  decidedMessage,
  decisionBody,
  SettingsRequestView,
} from "./SettingsRequest";
import { SubCardRow } from "./SubCardRow";
import { othersCommentsOn } from "./seen";
import { type SendContent, sameSendContent, useSendKeys } from "./sendKeys";
import { leavesTooLittleRoom, useCardHeader } from "./useCardHeader";
import { WritesOffNote } from "./WritesOff";
import { WrittenTime } from "./WrittenTime";

/** Either card the board shows. */
export type DetailCard = KanbanCard | KanbanFreeCard;

const NO_COLUMNS: readonly KanbanColumn[] = [];
const NO_CARDS: readonly DetailCard[] = [];
const NO_NAMES: readonly string[] = [];
const NO_ENTRIES: readonly KanbanEntry[] = [];
const NO_ALIASES: Aliases = {};
type SentReply = KanbanEntry & { intent: number };
const NONE_SENT: Readonly<Record<string, SentReply>> = {};

// Scroll events can arrive after the reveal returns, or after layout clamps it.
const cardScrolls = new WeakMap<
  HTMLElement,
  { active: boolean; top: number }
>();
function revealInCard(
  entry: HTMLElement | null | undefined,
  options: ScrollIntoViewOptions,
): void {
  const body = entry?.closest<HTMLElement>('[data-testid="kanban-card-body"]');
  if (body == null) return;
  scrollInCard(body, () => entry?.scrollIntoView?.(options));
}

/** A line kept in view stays there until the card has been still this long. */
const KEEP_QUIET_MS = 1000;
/** And never longer than this, however the card goes on moving. */
const KEEP_MOST_MS = 5000;
/** A person's own press, touch, wheel or key, anywhere on the page. */
const READER_INPUTS = [
  "pointerdown",
  "wheel",
  "touchstart",
  "keydown",
] as const;

/**
 * Brings `entry` into its card's body a frame from now, and keeps it there
 * while the card settles. The thread, the box and the keyboard each move it a
 * frame or more later, and WebKit moves the body's scroll as they do, in ways
 * the card cannot tell from a reader's scroll. So only the reader's own press,
 * touch, wheel or key ends it early; else the card being still for
 * `KEEP_QUIET_MS`, or `KEEP_MOST_MS` in all.
 *
 * @returns what ends it
 */
function keepInCardView(entry: HTMLElement | null): () => void {
  const body = entry?.closest<HTMLElement>('[data-testid="kanban-card-body"]');
  if (entry == null || body == null) return () => {};
  const doc = body.ownerDocument;
  const dock = body.parentElement?.querySelector("[data-card-dock]") ?? null;
  // An observer's report already queued can still arrive once it is ended.
  let live = true;
  const reveal = () => {
    if (live && entry.isConnected) revealInCard(entry, { block: "nearest" });
  };
  let quiet = 0;
  const moved = () => {
    if (!live) return;
    window.clearTimeout(quiet);
    quiet = window.setTimeout(end, KEEP_QUIET_MS);
    reveal();
  };
  // The body's own size, and what is drawn in it above the line.
  const observer =
    typeof ResizeObserver === "undefined" ? null : new ResizeObserver(moved);
  observer?.observe(body);
  for (const child of body.children) observer?.observe(child);
  if (dock !== null) observer?.observe(dock);
  body.addEventListener("scroll", moved);
  for (const input of READER_INPUTS)
    doc.addEventListener(input, end, { capture: true, passive: true });
  const most = window.setTimeout(end, KEEP_MOST_MS);
  quiet = window.setTimeout(end, KEEP_QUIET_MS);
  // A frame later, after the header has come back over the body and the body
  // has been scrolled to keep its text in place (`useCardHeader`).
  let frame: number | null = requestAnimationFrame(() => {
    frame = null;
    reveal();
  });
  function end(): void {
    live = false;
    if (frame !== null) cancelAnimationFrame(frame);
    frame = null;
    window.clearTimeout(quiet);
    window.clearTimeout(most);
    observer?.disconnect();
    body?.removeEventListener("scroll", moved);
    for (const input of READER_INPUTS)
      doc.removeEventListener(input, end, { capture: true });
  }
  return end;
}

function scrollInCard(body: HTMLElement, change: () => void): void {
  const previous = cardScrolls.get(body);
  const before = body.scrollTop;
  const own = { active: true, top: before };
  cardScrolls.set(body, own);
  try {
    change();
  } finally {
    own.top = body.scrollTop;
    own.active = false;
    // A no-op must not claim a reader's queued scroll, or erase a real reveal.
    if (own.top === before && cardScrolls.get(body) === own) {
      if (previous === undefined) cardScrolls.delete(body);
      else cardScrolls.set(body, previous);
    }
  }
}

// Readiness supplies the baseline; only an explicit fold overrides it.
function useBaselineFold(
  baseline: boolean,
): [boolean, (folded: boolean) => void] {
  const [chosen, setChosen] = useState<boolean | null>(null);
  return [chosen ?? baseline, setChosen];
}

function CardDetails({
  text,
  links,
  startsFolded,
}: {
  text: string;
  links: KanbanLink[] | undefined;
  startsFolded: boolean;
}): ReactElement {
  const [folded, setFolded] = useBaselineFold(startsFolded);
  return (
    <Fold
      title="Details"
      testId="kanban-card-details"
      folded={folded}
      onFoldedChange={setFolded}
      labelClassName="text-label"
      bodyClassName="mt-1 wrap-anywhere whitespace-break-spaces"
    >
      <CardBody text={text} links={links} />
    </Fold>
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
 * Marks `panel` with `data-card-tight` while the whole header leaves the
 * thread and its pinned box too little room: the thread is shorter than
 * `THREAD_MIN_PX`, or the box no longer fits its own area and scrolls inside
 * it. `phoneInputs.css` then gives most of the header's height back while the
 * keyboard is up: a title that wraps, on a zoomed phone, otherwise leaves
 * Send out of sight. The pinned box says who it goes to on its label line in
 * place of its "To" row while nothing in it has focus (`Composer`).
 *
 * Decided with the header whole, so the header giving way never feeds back
 * into the decision. The flip is read and undone inside one task, before any
 * paint.
 */
export function markTightPanel(panel: HTMLElement): void {
  delete panel.dataset.cardTight;
  if (leavesTooLittleRoom(panel)) panel.dataset.cardTight = "";
}

/** The surface every kept answer is named under, then its card and question. */
const ANSWER_SURFACE = "board-answer";

/** One open question's answer, kept until it is sent (`fieldDraft.ts`). */
export function answerDraftKey(cardId: string, questionId: string): string {
  return fieldDraftKey(ANSWER_SURFACE, cardId, questionId);
}

/**
 * The first line of a thread item, a comment's or a question's: who wrote it,
 * then at the right edge the fold arrow leading its controls. The whole line
 * folds the item (DL-564). A long name wraps within its own room and never
 * runs under the controls; where the line is too narrow for both, the
 * controls go to the line under it, still at the right, the arrow leading
 * them, so it is never alone on a line.
 */
function EntryHead({
  children,
  controls,
  folded,
  onToggle,
  what,
  bodyId,
  foldable = true,
}: {
  children: ReactNode;
  controls?: ReactNode;
  folded: boolean;
  onToggle: () => void;
  what: string;
  bodyId: string;
  /** False where nothing lies under the line: it is words, with no fold. */
  foldable?: boolean;
}): ReactElement {
  if (!foldable)
    return (
      <div
        data-entry-head=""
        className="flex min-h-(--touch-target) min-w-0 flex-wrap items-center gap-x-3 gap-y-0.5"
      >
        <p
          data-entry-by=""
          className="min-w-0 flex-[1_1_auto] text-small wrap-anywhere text-muted-foreground"
        >
          {children}
        </p>
        {controls ? (
          <div className="ml-auto flex flex-wrap items-center justify-end gap-x-3 gap-y-1">
            {controls}
          </div>
        ) : null}
      </div>
    );
  return (
    <FoldBar
      data-entry-head=""
      folded={folded}
      onToggle={onToggle}
      what={what}
      bodyId={bodyId}
      controls={controls}
      arrowLeads
    >
      {/* A name of one word, an agent's id among them, breaks anywhere
          rather than running out of its room. As wide as its words: a short
          line keeps the controls beside it; one too long for both sends the
          controls to the next line and has the whole line itself, never
          squeezed to a sliver. */}
      <p
        data-entry-by=""
        className="min-w-0 flex-[1_1_auto] text-small wrap-anywhere text-muted-foreground"
      >
        {children}
      </p>
    </FoldBar>
  );
}

/**
 * One reply, comment or outcome: who wrote it, then its text and files, which
 * fold away with the one fold arrow at the end of that first line (DL-546
 * item 1). Folded, the line still says whose it is. Text whose Markdown shows
 * differently rendered also has the switch to its raw text.
 *
 * @param kind what it is, said with its arrow and switch: "reply", "comment"
 */
function Entry({
  entry,
  kind,
  under,
  fresh = false,
  linked = false,
  startsFolded = false,
  respond,
}: {
  entry: KanbanEntry;
  kind: string;
  /** Folded at first: one the card did not open on (DL-613). */
  startsFolded?: boolean;
  /** The level of the heading the entry is listed under. */
  under: HeadingLevel;
  /** Written by someone else while the card was open. */
  fresh?: boolean;
  /** The one a tapped push opened. */
  linked?: boolean;
  /**
   * Respond and Respond all, on an entry someone else wrote: each opens the
   * comment box addressed to exactly whom it says (DL-555 item 3). `all` is
   * absent when it would address no one Respond does not.
   */
  respond?: Respond;
}): ReactElement {
  const [shownAs, setShownAs] = useState<ShownAs>("rendered");
  const [folded, setFolded] = useBaselineFold(startsFolded);
  const bodyId = useId();
  const what = `${kind} by ${entry.author}`;
  return (
    <li
      data-entry-id={entry.id}
      data-entry-new={fresh || undefined}
      // Focus lands here from a tapped push or the "New comment" button.
      tabIndex={-1}
      className={`flex flex-col gap-1.5 rounded-md border py-1 pr-1 pl-3 focus-visible:outline-2 focus-visible:outline-ring ${
        fresh || linked ? "border-primary" : ""
      }`}
    >
      <EntryHead
        folded={folded}
        onToggle={() => setFolded(!folded)}
        what={what}
        bodyId={bodyId}
        controls={
          <>
            {respond !== undefined && (
              <RespondButtons respond={respond} author={entry.author} />
            )}
            {!folded && rendersDifferently(entry.body) && (
              <ShownAsSwitch
                shownAs={shownAs}
                onChange={setShownAs}
                of={what}
              />
            )}
            <WrittenTime at={entry.sent_at} />
            <EntryDetails item={entry} what={detailsWhat(entry, kind)} />
          </>
        }
      >
        {fresh && (
          <>
            {/* What the reader has not seen yet: bold marks it (DL-598). */}
            <span className="font-bold text-primary">New</span>
            {" · "}
          </>
        )}
        {entry.author}
      </EntryHead>
      <div
        id={bodyId}
        hidden={folded}
        className="flex flex-col gap-1.5 pr-2 pb-1.5"
      >
        <CardText
          text={entry.body}
          shownAs={shownAs}
          under={under}
          links={entry.links}
        />
        <LinkRow links={entry.links} of={kind} />
        <AttachmentList attachments={entry.attachments} />
        <DeliveryLine item={entry} />
      </div>
    </li>
  );
}

/** What an entry's Respond and Respond all do. */
interface Respond {
  unavailable: boolean;
  one: () => void;
  /** Who Respond all addresses, and what it does; absent when it says nothing more. */
  all?: { names: string[]; run: () => void };
}

/**
 * Respond and Respond all, in an entry's first line. Each puts the pinned
 * comment box under the reader's hand already addressed, as a question's
 * Reply does: focus moves inside the press, so the phone raises its keyboard.
 */
function RespondButtons({
  respond,
  author,
}: {
  respond: Respond;
  author: string;
}): ReactElement {
  const size = isPhoneBuild() ? "touch" : "sm";
  return (
    <>
      <Button
        type="button"
        variant="outline"
        size={size}
        data-reply-button=""
        data-respond="one"
        // The visible word first, so a voice command that says it still works.
        aria-label={`Respond to ${author}`}
        aria-disabled={respond.unavailable || undefined}
        onMouseDown={(e) => e.preventDefault()}
        onClick={respond.one}
      >
        Respond
      </Button>
      {respond.all !== undefined && (
        <Button
          type="button"
          variant="outline"
          size={size}
          data-reply-button=""
          data-respond="all"
          aria-label={`Respond all: ${respond.all.names.join(", ")}`}
          aria-disabled={respond.unavailable || undefined}
          onMouseDown={(e) => e.preventDefault()}
          onClick={respond.all.run}
        >
          Respond all
        </Button>
      )}
    </>
  );
}

/**
 * The card's heading levels: its title, a section, a question. Card text
 * names the one it sits under, so its own headings go below it.
 */
const TITLE_LEVEL = 2;
const SECTION_LEVEL = 3;
const QUESTION_LEVEL = 4;

/**
 * A board card's own text, with the switch to its raw text under it where
 * its Markdown shows differently.
 */
function CardBody({
  text,
  links,
}: {
  text: string;
  links: KanbanLink[] | undefined;
}): ReactElement {
  const [shownAs, setShownAs] = useState<ShownAs>("rendered");
  return (
    <div className="flex flex-col gap-1.5">
      <CardText
        text={text}
        shownAs={shownAs}
        under={TITLE_LEVEL}
        links={links}
      />
      <LinkRow links={links} of="card" />
      {rendersDifferently(text) && (
        <div className="flex justify-end">
          <ShownAsSwitch
            shownAs={shownAs}
            onChange={setShownAs}
            of="this card's text"
          />
        </div>
      )}
    </div>
  );
}

/**
 * A part of the open card under a heading of its own, which folds and
 * unfolds from its whole heading line with the shared arrow (DL-610 item 3).
 * Folded at first unless it holds what the card opens on (DL-613).
 *
 * @param what the arrow's name, "comments" for "Hide comments", where the
 *   heading carries a count
 */
function Section({
  title,
  what,
  startsFolded,
  children,
}: {
  title: string;
  what: string;
  startsFolded: boolean;
  children: ReactNode;
}): ReactElement {
  const id = useId();
  const [folded, setFolded] = useBaselineFold(startsFolded);
  return (
    <section aria-labelledby={id}>
      <Fold
        title={title}
        what={what}
        folded={folded}
        onFoldedChange={setFolded}
        label={
          <h3 id={id} className="text-section">
            {title}
          </h3>
        }
        bodyClassName="flex flex-col gap-2 pt-1"
      >
        {children}
      </Fold>
    </section>
  );
}

/** The word the card's history is shown under, changed here alone. */
export const HISTORY_WORD = "History";

/**
 * The lines the board wrote as the card changed (moved, pinned, recoloured,
 * archived, put under another card), oldest first, apart from its thread:
 * they count for nothing, so they stay folded until opened. Not drawn for a
 * card with none.
 */
function HistoryFold({
  history,
}: {
  history: readonly KanbanEntry[];
}): ReactElement | null {
  if (history.length === 0) return null;
  const changes = counted(history.length, "change", "changes");
  return (
    <Section
      title={`${HISTORY_WORD} (${history.length})`}
      what={`${HISTORY_WORD.toLowerCase()}, ${changes}`}
      startsFolded
    >
      <ol data-testid="kanban-history" className="flex flex-col gap-1">
        {history.map((line) => (
          <li
            key={line.id}
            data-history-id={line.id}
            className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-0.5"
          >
            <p className="min-w-0 flex-[1_1_auto] text-small text-muted-foreground wrap-anywhere">
              {line.author}: {line.body}
            </p>
            <WrittenTime at={line.sent_at} />
            <EntryDetails
              item={line}
              what={detailsWhat(line, "board change")}
            />
          </li>
        ))}
      </ol>
    </Section>
  );
}

/** What the panel says once a reply is accepted. */
export function answeredMessage(outcome: CardAnswerOutcome): string {
  if (outcome.run_id === null) return "Reply saved.";
  return `Reply sent. Run ${outcome.run_status ?? "status unknown"}.`;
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
 * recorded it, so its question is read before anything turns red. The board's
 * counts wake that check after a link recovers. `boardError` says why an
 * authoritative read failed.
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

/**
 * The decision the card shows on settings request `questionId`, read now;
 * `null` when it shows none yet or the card cannot be read, which settles
 * nothing.
 */
async function decisionOn(
  client: HyllaClient,
  cardId: string,
  questionId: string,
): Promise<{ answer: KanbanEntry; approved: boolean } | null> {
  try {
    const read = await client.kanbanCard(cardId);
    const card = read.free_card ?? read.card;
    const answer = card?.questions
      .find((q) => q.id === questionId)
      ?.answers.find((a) => a.settings_decision !== undefined);
    if (answer?.settings_decision === undefined) return null;
    return { answer, approved: answer.settings_decision.approved };
  } catch (err) {
    console.warn(
      `board: the card could not be read to check the decision: ${err instanceof Error ? err.message : String(err)}`,
    );
    return null;
  }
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
 * Whether `text`, kept for `question`, is stranded on it: the question has
 * answers and none of them is this text. An answer of the same words is the
 * text having landed, as a slow send can.
 */
export function strandedOn(question: KanbanQuestion, text: string): boolean {
  if (question.answers.length === 0 || text.trim() === "") return false;
  // A decision's words are the person's comment, under the board's own line.
  return !question.answers.some(
    (a) => (a.settings_decision?.comment ?? a.body).trim() === text.trim(),
  );
}

/** How the pinned box is shown: its fold, and its way back to a comment. */
interface DockShape {
  fold: { folded: boolean; onToggle: () => void; what: string };
  /** Turns a reply into a comment; absent on the comment box. */
  commentInstead?: () => void;
  /** The box holds nothing more to show for its question. */
  release: () => void;
  /** The whole card: files dropped anywhere on it go with the box. */
  dropRegion: HTMLElement | null;
}

/** The pinned box's name in its fold arrow: a reply is a comment too. */
const DOCK_WHAT = "comment box";

/**
 * The pinned box replying to one question. `closed` is a question that was
 * replied to or withdrawn while this box held other text: the box stays, with
 * the text still in it, and says so instead of offering to send. Who closed
 * it is not known here: a send of this reader's that got no response can land
 * after the text was changed.
 */
function AnswerForm({
  cardId,
  cardTitle,
  question,
  threadHeld,
  threadStale,
  headingId,
  client,
  onSending,
  onAnswered,
  onStale,
  reads,
  misses,
  boxRef,
  dock,
  defaultTo,
  keptTo,
  seen,
  choices,
}: {
  cardId: string;
  /** The card's title, as a link to one of its own comments names it. */
  cardTitle: string;
  question: KanbanQuestion;
  threadHeld: boolean;
  threadStale: boolean;
  /** Who the reply goes to unless the person picks otherwise. */
  defaultTo: readonly string[];
  /** Who a pick kept on the device goes to on the card as it is now. */
  keptTo: (kept: KeptRecipients) => string[];
  /** The newest recipients change on the card, kept with a pick. */
  seen: string | null;
  /** Everyone the person may pick. */
  choices: readonly string[];
  /**
   * The question's heading, which names the box: its words as shown, so a
   * screen reader hears rendered Markdown, not its marks.
   */
  headingId: string;
  client: HyllaClient;
  /**
   * The reply landed; `text` is what was sent, to `to`, and `said` what the
   * card says of it in place of the usual words.
   */
  onAnswered: (
    outcome: CardAnswerOutcome,
    text: string,
    to: string[],
    intent: number,
    said?: string,
  ) => void;
  onSending: () => number;
  onStale?: () => void;
  reads: number;
  misses: number;
  boardError: string | null;
  boxRef?: Ref<HTMLTextAreaElement>;
  dock: DockShape;
}): ReactElement | null {
  // Kept on the device until sent: closing the card, leaving the screen, a
  // dropped link and a relaunch all leave the reply as it was typed.
  const [text, setText, draftSent] = useFieldDraft(
    answerDraftKey(cardId, question.id),
  );
  const closed = threadHeld && question.answers.length > 0;
  const [state, setState] = useState<AnswerState>({ kind: "idle" });
  // Files saved on the desktop for this reply, sent with it.
  const [files, setFiles] = useState<SavedAttachment[]>([]);
  const [links, setLinks] = useKeptLinks(answerDraftKey(cardId, question.id));
  // Whoever asked and the default recipients, until the person picks others;
  // what they pick is kept with the text.
  const toKey = answerToKey(cardId, question.id);
  // Read against the card each time: a change on it since the pick takes the
  // names it removed off the kept list too (DL-694 item 1).
  const [kept, setKept] = useState(() => readKept(toKey));
  const to = kept === null ? [...defaultTo] : keptTo(kept);
  const setTo = (names: string[]): void => {
    keepRecipients(toKey, names, seen);
    setKept({ names, seen });
  };
  // Kept on the board too, so every device the person uses opens it (DL-738).
  const target = useMemo(
    () => ({ card_id: cardId, question_id: question.id }),
    [cardId, question.id],
  );
  const board = useBoardDraft({
    client,
    // A closed question's reply is kept to copy, never sent: not the board's.
    target: closed ? null : target,
    key: answerDraftKey(cardId, question.id),
    label: `Your answer on “${cardTitle}”`,
    text,
    setText,
    to,
    setTo,
    links,
    setLinks,
  });

  // The board keeps polling through a slow send, so the counts that matter are
  // the ones when the send gave up, not when it began.
  const countsNow = useRef({ reads, misses });
  countsNow.current = { reads, misses };
  const sending = state.kind === "sending" || state.kind === "checking";
  // A settings request takes only Approve or Deny, and words are optional.
  const asks = question.settings_request !== undefined;
  // Which of the two is on its way, for its button's words.
  const [deciding, setDeciding] = useState<CardDecision | null>(null);
  // The server refuses a blank answer too; refusing here spares the round trip.
  const sendable =
    threadHeld && !threadStale && (asks || text.trim() !== "") && !sending;

  useEffect(() => {
    if (state.kind !== "checking") return;
    if (reads === state.reads && misses === state.misses) return;
    let current = true;
    // A light board read cannot establish what this question's thread holds.
    void client.kanbanCard(cardId).then(
      (read) => {
        if (!current) return;
        const card = read.free_card ?? read.card;
        const answered = card?.questions.find((q) => q.id === question.id)
          ?.answers.length;
        if (answered) onStale?.();
        else setState({ kind: "failed", message: state.message, unsure: true });
      },
      (err: unknown) => {
        if (!current) return;
        setState({
          kind: "failed",
          message: state.message,
          unsure: true,
          boardError: err instanceof Error ? err.message : String(err),
        });
      },
    );
    return () => {
      current = false;
    };
  }, [state, client, cardId, question.id, reads, misses, onStale]);

  // A tap, the click WebKit may still send after it and the keyboard chord
  // can all land before the render that disables Send: the first one sends,
  // and the rest find it on its way.
  const inFlight = useRef(false);
  const submit = async (decision?: CardDecision): Promise<void> => {
    if (inFlight.current || !sendable || closed || board.gone) return;
    if (to.length === 0) return;
    // A settings request is answered by a decision, never by words alone.
    if (asks !== (decision !== undefined)) return;
    inFlight.current = true;
    const intent = onSending();
    setDeciding(decision ?? null);
    setState({ kind: "sending" });
    try {
      const outcome =
        decision !== undefined
          ? await client.kanbanCardDecide(
              cardId,
              question.id,
              decision,
              text,
              to,
            )
          : files.length === 0 && linksInText(text, links).length === 0
            ? await client.kanbanCardAnswer(cardId, question.id, text, to)
            : await client.kanbanCardAnswer(
                cardId,
                question.id,
                text,
                to,
                files.map((f) => f.path),
                linksInText(text, links),
              );
      // Sent: the one moment the kept copy goes, and the text with it, so
      // the answered question never reads as still holding text to send.
      draftSent();
      void board.sent();
      keepRecipients(toKey, null);
      setText("");
      setFiles([]);
      setLinks([]);
      setState({ kind: "answered" });
      if (decision !== undefined) {
        const shown = question.settings_request?.changes.length ?? 0;
        onAnswered(
          outcome,
          decisionBody(decision, text, shown),
          to,
          intent,
          decidedMessage(decision, shown),
        );
      } else onAnswered(outcome, text, to, intent);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      const dropped = droppedUnderway(err);
      // A decision the desktop did not answer may still have been recorded,
      // and the card says so from the moment it is: read it, and say what
      // it holds rather than that nobody knows.
      const decided =
        decision !== undefined && (noReply(err) || dropped)
          ? await decisionOn(client, cardId, question.id)
          : null;
      if (decision !== undefined && decided !== null) {
        draftSent();
        void board.sent();
        keepRecipients(toKey, null);
        setText("");
        setState({ kind: "answered" });
        const shown = question.settings_request?.changes.length ?? 0;
        onAnswered(
          {
            answer_id: decided.answer.id,
            run_id: null,
            step_key: null,
            run_status: null,
          },
          decided.answer.body,
          decided.answer.to ?? [],
          intent,
          decidedAs(decision, decided.approved, shown),
        );
        onStale?.();
        return;
      }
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

  // On a finger's lift, as Send is (`Composer`): iOS can hold the click back.
  const approveTap = useTap(() => void submit("approve"));

  // The panel announces the outcome; the question re-renders closed on the next read.
  if (state.kind === "answered") return null;

  const notices = (
    <>
      {state.kind === "checking" && (
        <p
          role="status"
          data-testid="kanban-answer-checking"
          className="text-body text-muted-foreground"
        >
          {state.dropped
            ? "The link dropped before your computer responded. Checking the board once it's back…"
            : "No response yet. Checking the board…"}
        </p>
      )}
    </>
  );
  // Over the box, with the text it is about (`Composer`'s `refused`).
  const refused = state.kind === "failed" && (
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
              ? "No response yet"
              : asks
                ? "Nothing was decided"
                : "Reply refused"}
        </AlertTitle>
        <AlertDescription>
          {state.away
            ? "This device can't reach your computer right now. Your text is kept."
            : state.unsure
              ? state.boardError !== undefined
                ? "The desktop did not respond, and the board could not be read to check. Your text is kept."
                : // No response settles nothing, and neither does one
                  // board read: the reply can land later, and a card off
                  // the board is not on it to be read.
                  asks
                  ? "The desktop did not respond, and the card shows no decision yet. Hylla cannot tell if yours will land. Your text is kept."
                  : "The desktop did not respond, so Hylla cannot tell if your reply was saved. Your text is kept."
              : refusalReason(state.message)}
        </AlertDescription>
        {!state.away && !state.unsure && (
          <p className="text-body">Your text is kept.</p>
        )}
        {state.boardError !== undefined && (
          <p className="text-body break-words">
            Board read failed: {state.boardError}
          </p>
        )}
        {state.unsure && <More title="More">{state.message}</More>}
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
  );

  return (
    <Composer
      client={client}
      testId="kanban-answer-form"
      // The question shows once, above; the box does not restate it
      // (DL-559 item 3). A screen reader still hears which it answers
      // (`namedBy`).
      // Short, so a narrow box shows it whole.
      label={asks ? "Reason (optional)" : "Your reply"}
      labelExtra={
        // The reply's own ×, as a chat app's reply line has: it leaves the
        // label the line's width on a narrow phone.
        dock.commentInstead !== undefined && (
          <Button
            type="button"
            variant="ghost"
            size={isPhoneBuild() ? "icon-touch" : "icon-sm"}
            className="shrink-0"
            aria-label="Comment instead"
            title="Comment instead"
            disabled={sending}
            onMouseDown={(e) => e.preventDefault()}
            onClick={dock.commentInstead}
          >
            <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
          </Button>
        )
      }
      namedBy={{
        lead: asks ? "Your answer to:" : "Your reply to:",
        id: headingId,
      }}
      fold={dock.fold}
      dropRegion={dock.dropRegion}
      recipients={{ picked: to, choices, onChange: setTo }}
      text={text}
      setText={setText}
      files={files}
      setFiles={setFiles}
      filesLabel="Files sent with your reply"
      filesTestId="kanban-answer-files"
      sending={sending}
      sendable={sendable && !closed}
      heldWhy={board.gone ? CARD_DELETED_HELD : undefined}
      sendLabel={
        state.kind === "checking"
          ? "Checking…"
          : asks
            ? state.kind === "sending" && deciding === "deny"
              ? "Denying…"
              : "Deny"
            : state.kind === "sending"
              ? "Sending…"
              : "Send reply"
      }
      // Deny says what it does at every width: "Send" would hide that it
      // refuses the change.
      sendLabelShort={sending || asks ? undefined : "Send"}
      onSend={() => void submit(asks ? "deny" : undefined)}
      // Approve is the main action and Deny the other; Ctrl+Enter only
      // ever denies, which changes nothing.
      sendVariant={asks ? "outline" : "default"}
      beforeSend={
        asks && (
          <Button
            type="button"
            data-testid="kanban-settings-approve"
            // As Send beside it (`Composer`): never natively disabled, so a
            // second tap never falls through to what is under it, and a press
            // keeps focus in the box. `submit` acts only while sendable.
            aria-disabled={!sendable || closed || undefined}
            onMouseDown={(e) => e.preventDefault()}
            {...approveTap}
          >
            {state.kind === "sending" && deciding === "approve"
              ? "Approving…"
              : "Approve"}
          </Button>
        )
      }
      withoutFiles={asks}
      // Said plainly: the keys press Deny, never Approve.
      shortcutLine={asks ? "Ctrl+Enter or ⌘+Enter presses Deny." : undefined}
      closed={closed}
      previewOf="your reply"
      previewUnder={QUESTION_LEVEL}
      maxLines={COMPOSER_MAX_LINES}
      // A settings decision carries words only.
      linking={asks ? undefined : { links, setLinks, cardId, cardTitle }}
      boxRef={boxRef}
      notices={
        <>
          {notices}
          <DraftUnreachedNotice draft={board} />
        </>
      }
      refused={
        (refused || board.clash !== null || notKept(board)) && (
          <>
            <DraftClashNotice draft={board} />
            <DraftNotKeptNotice draft={board} />
            {refused}
          </>
        )
      }
      footer={
        closed ? (
          <>
            {/* One idea per line: what happened, what became of the text. */}
            <p
              role="status"
              data-testid="kanban-answer-closed"
              className="text-body"
            >
              This question was closed.
              <br />
              Your text is kept here to copy.
            </p>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <CopyText text={text} />
              <Button
                type="button"
                variant="ghost"
                size="touch"
                onClick={() => {
                  setText("");
                  dock.release();
                }}
              >
                Discard my text
              </Button>
            </div>
          </>
        ) : undefined
      }
    />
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
 * Brings the question or comment a tapped push named into view, and moves
 * focus to it, or, for an open question where the build focuses a box
 * unasked, to the pinned box replying to it. `box` is the pinned box, already
 * replying to the question while it is open. `false` when the panel does not
 * hold it.
 */
function focusLinkedQuestion(
  nodeId: string,
  box: HTMLTextAreaElement | null,
): boolean {
  const panel = document.querySelector('[data-testid="kanban-card-detail"]');
  const item =
    [
      ...(panel?.querySelectorAll<HTMLElement>("[data-question-id]") ?? []),
    ].find((el) => el.dataset.questionId === nodeId) ??
    entryIn(panel, nodeId) ??
    undefined;
  if (item === undefined) return false;
  const open = item.dataset.questionOpen === "true";
  if (box === null || !open || !focusesBoxUnasked()) item.focus();
  else focusComposerBox(box);
  revealInCard(item, { block: "center" });
  return true;
}

/** Opens a linked file's pinned lines: previewed, or full size. */
type OpenLinked = (opening: LinkedFileOpening) => void;

/** The card's file a file link names, or `undefined` when it is not on it. */
function linkedFile(
  card: DetailCard,
  link: KanbanLink,
): { file: KanbanAttachment; lines: LinkedLines } | undefined {
  const target = link.target;
  if (target.kind !== "file") return undefined;
  const file = cardAttachments(card).find(
    (a) => a.attachment_id === target.attachment_id,
  );
  return file === undefined ? undefined : { file, lines: target.lines };
}

/**
 * What pressing a link in the card's text does. A card or a comment opens by
 * the board's one linked jump, as a tapped push does, so the way back and the
 * "not on the board" notice are the same. A file opens full size at its
 * pinned lines, read by its pin, asking first where it must. A person is not
 * a link, and a file not on the card opens nothing.
 */
function linkOpener(
  card: DetailCard,
  openLinked: OpenLinked,
): (link: KanbanLink) => ((from: HTMLElement) => void) | null {
  return (link) => {
    const target = link.target;
    switch (target.kind) {
      case "card":
      case "comment":
        return () => requestQuestion(target.id, linkTargetWhat(target));
      case "file": {
        const found = linkedFile(card, link);
        return found === undefined
          ? null
          : (from) =>
              openLinked({
                attachment: found.file,
                lines: found.lines,
                from,
                how: "press",
              });
      }
      // A person is not a link; what the reader may not see opens nothing.
      case "person":
      case "unseen":
        return null;
    }
  };
}

/** What Space on a link of the card previews: only a file on the card. */
function linkPreviewer(
  card: DetailCard,
  openLinked: OpenLinked,
): (link: KanbanLink) => LinkPreviewOpen | null {
  return (link) => {
    const found = linkedFile(card, link);
    return found === undefined
      ? null
      : (from, how) =>
          openLinked({ attachment: found.file, lines: found.lines, from, how });
  };
}

/**
 * What the open card gives everything in it: its files, how its links open,
 * and what its link rows name them by.
 */
function CardHost({
  files,
  openLink,
  previewLink,
  linkRows,
  children,
}: {
  files: AttachmentHost;
  openLink: ((link: KanbanLink) => ((from: HTMLElement) => void) | null) | null;
  previewLink: ((link: KanbanLink) => LinkPreviewOpen | null) | null;
  linkRows: LinkRowHost | null;
  children: ReactNode;
}): ReactElement {
  return (
    <AttachmentContext.Provider value={files}>
      <LinkOpenerContext.Provider value={openLink}>
        <LinkPreviewerContext.Provider value={previewLink}>
          <LinkRowContext.Provider value={linkRows}>
            {children}
          </LinkRowContext.Provider>
        </LinkPreviewerContext.Provider>
      </LinkOpenerContext.Provider>
    </AttachmentContext.Provider>
  );
}

/** A field: a touch on one gives it focus, and the keyboard follows it. */
const FIELD =
  'input, textarea, select, [contenteditable]:not([contenteditable="false"])';

/** A question's Reply: it puts the reply in the pinned box being typed in. */
const REPLY_BUTTON = "[data-reply-button]";

/**
 * Whether a touch at `target` leaves the keyboard up while a box in `panel`
 * is typed in (DL-495 item 6): one on the card's header, on the pinned box's
 * own form (its box and its Send), on a question's Reply, on another field,
 * which takes the keyboard over, or on the bar above the keyboard. Anywhere
 * else, the thread's text above all, puts it away, as other apps do.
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
    target.closest(COMPOSER) !== null ||
    target.closest(REPLY_BUTTON) !== null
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
  if (question.error) return { headline: null, detail: null };
  const { headline, detail } = questionText(question);
  const body = card.body?.trim() ? card.body : card.title;
  if (question.title === null && sameWords(question.body, body)) {
    return { headline: null, detail: null };
  }
  return {
    headline: sameWords(headline, card.title) ? null : headline,
    detail: sameWords(detail, body) ? null : detail,
  };
}

/** The DOM id of a question's own heading, which names its reply box. */
function questionHeadingId(index: number): string {
  return `${questionDomId(index)}-heading`;
}

/**
 * What names a question: its heading's id. A question asked in the card's own
 * words is named by the card's title, which is drawn once (DL-521 item 11).
 */
function questionName(
  question: KanbanQuestion,
  index: number,
  card: { title: string; body: string | null },
  cardTitleId: string,
): { id: string } {
  const { headline } = questionShown(question, card);
  return { id: headline === null ? cardTitleId : questionHeadingId(index) };
}

/**
 * One question in the thread: a comment that asks, its replies under it as
 * comments, and its Reply, which puts the pinned box on it.
 */
function QuestionItem({
  cardId,
  cardWords,
  cardTitleId,
  question,
  index,
  questions,
  linked,
  sent,
  replying,
  onReply,
  respond,
  bodyIntent,
}: {
  cardId: string;
  bodyIntent: RefObject<number>;
  /** Respond and Respond all for a reply, absent on the reader's own. */
  respond: (entry: KanbanEntry) => Respond | undefined;
  /** The card's title and body, which a question never repeats. */
  cardWords: { title: string; body: string | null };
  /** The card's title, which names a question asked in the card's words. */
  cardTitleId: string;
  question: KanbanQuestion;
  index: number;
  questions: KanbanQuestion[];
  /** The question a tapped push opened. */
  linked: boolean;
  /**
   * The reply this reader sent from here, shown until a board read holds
   * it. A card that left the board is not read again, and its question must
   * not go on saying Open over a reply that was saved.
   */
  sent: SentReply | null;
  /** The pinned box is replying to it. */
  replying: boolean;
  onReply: () => void;
}): ReactElement {
  const answers =
    question.answers.length > 0 || sent === null ? question.answers : [sent];
  const open = answers.length === 0;
  const settings = question.settings_request;
  const shown = questionShown(question, cardWords);
  const headline = shown.headline;
  // A settings request's words restate its changes for an agent or a push;
  // here the changes themselves show, from and to.
  const detail = settings === undefined ? shown.detail : null;
  // One switch for the whole question: its first line and the rest of it.
  const [shownAs, setShownAs] = useState<ShownAs>("rendered");
  // An open question is what the card waits on, so it shows with its Reply;
  // an answered one folds to its line, unless a push named it (DL-613).
  const [folded, setFolded] = useState(!open && !linked);
  // Unfolded in the same render that names it: the card moves focus to a
  // linked answer as that render lands, and a browser focuses nothing a
  // hidden fold holds.
  const [wasLinked, setWasLinked] = useState(linked);
  if (linked !== wasLinked) {
    setWasLinked(linked);
    if (linked) setFolded(false);
  }
  const bodyId = useId();
  // Only where its Markdown shows differently is there anything to switch.
  const switchToRaw = rendersDifferently(
    `${headline ?? ""}\n\n${detail ?? ""}`,
  ) ? (
    <ShownAsSwitch
      shownAs={shownAs}
      onChange={setShownAs}
      of={`question by ${question.author}`}
    />
  ) : null;
  const headingId = questionName(question, index, cardWords, cardTitleId).id;
  // Kept text on a closed question that is no longer stranded on it is this
  // reader's own reply, landed after its send gave up: sent, so the kept copy
  // goes.
  const keyed = answerDraftKey(cardId, question.id);
  const kept = readFieldDraft(keyed);
  const landed = !open && kept.trim() !== "" && !strandedOn(question, kept);
  useEffect(() => {
    if (!landed) return;
    clearFieldDraft(keyed);
    keepRecipients(answerToKey(cardId, question.id), null);
  }, [landed, keyed, cardId, question.id]);
  // The reply takes the box's place, and a long one pushes the line saying
  // it was sent below what shows. That line is kept in view as the send
  // lands and the card settles, once: a card opened again later is read from
  // its top. A reader who scrolled while it was on its way keeps their place.
  // Judged as it lands, before the new layout's own scrolls are dispatched.
  const sentLine = useRef<HTMLParagraphElement | null>(null);
  const wasSent = useRef(sent !== null);
  useLayoutEffect(() => {
    const landed = sent !== null && !wasSent.current;
    wasSent.current = sent !== null;
    if (!landed || sent === null || sent.intent !== bodyIntent.current) return;
    return keepInCardView(sentLine.current);
  }, [sent, bodyIntent]);
  const priorIndex =
    question.caused_by === null
      ? -1
      : questions.findIndex((q) => q.id === question.caused_by);
  // Asked in the card's own words, the question is the card's header, shown
  // once there (DL-559 item 3): this item draws no panel of its own and
  // nothing pointing back at it, and while it is open with the reply box
  // pinned below, it has nothing under its line, so no fold either.
  const asksTheCard = headline === null;
  const hasBody =
    !asksTheCard ||
    settings !== undefined ||
    question.caused_by !== null ||
    detail !== null ||
    (question.attachments?.length ?? 0) > 0 ||
    (question.links?.length ?? 0) > 0 ||
    !open ||
    sent !== null ||
    !replying;
  return (
    <li
      id={questionDomId(index)}
      tabIndex={-1}
      aria-labelledby={headingId}
      data-question-id={question.id}
      data-question-open={open}
      data-question-linked={linked || undefined}
      className={`flex flex-col gap-2 focus-visible:outline-2 focus-visible:outline-ring ${
        asksTheCard
          ? ""
          : `rounded-md border px-4 py-3 ${linked || replying ? "border-primary" : ""}`
      }`}
    >
      {question.error ? (
        <Alert role="alert" data-tone="error">
          <AlertDescription>{question.error}</AlertDescription>
        </Alert>
      ) : null}
      {headline !== null && !question.error ? (
        // A heading of the card's own, as its sections' are: the questions
        // lead the card, under no section of their own.
        <h3 id={headingId} className="text-section break-words">
          <CardText
            inline
            text={headline}
            shownAs={shownAs}
            under={SECTION_LEVEL}
            links={question.links}
          />
        </h3>
      ) : null}
      <EntryHead
        folded={folded}
        onToggle={() => setFolded((was) => !was)}
        what={`question by ${question.author}`}
        bodyId={bodyId}
        // A question with more to it has its switch with that text, out of
        // the room between the question and its replies. One drawn in none
        // of its own words has nothing to switch.
        controls={
          <>
            {!folded && detail === null && headline !== null && switchToRaw}
            <WrittenTime at={question.sent_at} />
            <EntryDetails
              item={question}
              what={detailsWhat({ ...question, kind: "question" })}
            />
          </>
        }
        // Nothing under the line to fold: the line is only words.
        foldable={hasBody}
      >
        Question · {question.error ? "Unreadable" : open ? "Open" : "Closed"} ·
        asked by {question.author}
      </EntryHead>
      {/* Folded, as a comment is: what it asks and who asked stay. */}
      <div
        id={bodyId}
        hidden={folded || !hasBody}
        className="flex flex-col gap-2"
      >
        {question.caused_by !== null && (
          <p className="text-body" data-follows-up={question.caused_by}>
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
                  {plainWords(questionText(questions[priorIndex]).headline)}
                </a>
              </>
            )}
          </p>
        )}
        {detail !== null && (
          <More title="Full question" ofId={headingId}>
            <div className="flex flex-col gap-1.5">
              <CardText
                text={detail}
                shownAs={shownAs}
                under={SECTION_LEVEL}
                links={question.links}
              />
              {switchToRaw !== null && (
                <div className="flex justify-end">{switchToRaw}</div>
              )}
            </div>
          </More>
        )}
        {settings !== undefined && (
          <SettingsRequestView
            request={settings}
            ofId={headingId}
            open={open}
          />
        )}
        <LinkRow links={question.links} of="question" />
        <AttachmentList attachments={question.attachments} />
        <DeliveryLine item={question} />
        {!open && (
          <ul aria-label="Replies" className="flex flex-col gap-2">
            {answers.map((a) => (
              <Entry
                key={a.id}
                entry={a}
                kind="reply"
                under={SECTION_LEVEL}
                respond={respond(a)}
              />
            ))}
          </ul>
        )}
        {/* Under the question, so the eye that was on it sees the reply went.
          The header's status line says it to a screen reader; this one is
          not a live region, so it is not heard twice. */}
        {sent !== null && (
          <p
            ref={sentLine}
            data-testid="kanban-answer-sent"
            className="flex items-center gap-1.5 text-body"
          >
            <HugeiconsIcon
              icon={Tick02Icon}
              aria-hidden="true"
              className="size-4 shrink-0"
            />
            {settings === undefined
              ? "Sent. Your reply is on the board."
              : "Sent. Your decision is on the board."}
          </p>
        )}
        {open &&
          (replying ? (
            // One of several questions says which the box answers; the
            // card's own question needs no pointer to the one box.
            asksTheCard ? null : (
              <p
                data-testid="kanban-replying-here"
                className="text-body text-muted-foreground"
              >
                {settings === undefined
                  ? "Your reply goes in the box below."
                  : "Approve or deny it in the box below."}
              </p>
            )
          ) : (
            <div>
              <Button
                type="button"
                variant="outline"
                size={isPhoneBuild() ? "touch" : "sm"}
                data-reply-button=""
                aria-describedby={headingId}
                onMouseDown={(e) => e.preventDefault()}
                onClick={onReply}
              >
                {settings === undefined ? "Reply" : "Approve or deny"}
              </Button>
            </div>
          ))}
      </div>
    </li>
  );
}

function Entries({
  title,
  kind,
  entries,
  empty,
  startsFolded,
}: {
  title: string;
  /** What one of them is called: "outcome". */
  kind: string;
  entries: KanbanEntry[];
  empty: string | null;
  startsFolded: boolean;
}): ReactElement | null {
  if (entries.length === 0 && empty === null) return null;
  return (
    <Section
      title={`${title} (${entries.length})`}
      what={title.toLowerCase()}
      startsFolded={startsFolded}
    >
      {entries.length === 0 ? (
        <p className="text-muted-foreground">{empty}</p>
      ) : (
        <ul className="flex flex-col gap-2">
          {entries.map((e) => (
            <Entry key={e.id} entry={e} kind={kind} under={SECTION_LEVEL} />
          ))}
        </ul>
      )}
    </Section>
  );
}

/** The surface every kept comment is named under, then its card. */
const COMMENT_SURFACE = "board-comment";

/** One card's comment, kept until it is sent (`fieldDraft.ts`). */
export function commentDraftKey(cardId: string): string {
  return fieldDraftKey(COMMENT_SURFACE, cardId);
}

/** Why Send is held once the card's draft was refused as deleted. */
const CARD_DELETED_HELD =
  "This card was deleted, so nothing can be sent to it.";

/**
 * The pinned box writing a comment on a card, in the one composer (DL-540
 * item 3), with its "+" for files. The files hang on the comment, so the card
 * shows them with the words they came with.
 */
function CommentForm({
  cardId,
  cardTitle,
  reads,
  misses,
  threadReady,
  client,
  onSaved,
  onSending,
  boxRef,
  dock,
  to,
  setTo,
  choices,
}: {
  cardId: string;
  /** The card's title, as a link to one of its own comments names it. */
  cardTitle: string;
  client: HyllaClient;
  reads: number;
  misses: number;
  threadReady: boolean;
  /** The comment landed, as this node, to `sentTo`, so the board is stale. */
  onSaved: (
    nodeId: string,
    sentTo: readonly string[],
    intent: number,
    keepEditor?: boolean,
  ) => void;
  /**
   * A send started: what was said about the last one no longer holds, and
   * "Comment saved." above a refusal would say the opposite of what happened.
   */
  onSending: () => number;
  boxRef?: Ref<HTMLTextAreaElement>;
  dock: DockShape;
  /**
   * Who it goes to. Held by the card, so Respond and Respond all can fill it
   * from the thread.
   */
  to: readonly string[];
  setTo: (to: string[]) => void;
  /** Everyone the person may pick. */
  choices: readonly string[];
}): ReactElement {
  const [text, setText, draftSent] = useFieldDraft(commentDraftKey(cardId));
  const [files, setFiles] = useState<SavedAttachment[]>([]);
  const [links, setLinks] = useKeptLinks(commentDraftKey(cardId));
  // Kept on the board too, so every device the person uses opens it (DL-738).
  const target = useMemo(() => ({ card_id: cardId }), [cardId]);
  const board = useBoardDraft({
    client,
    target,
    key: commentDraftKey(cardId),
    label: `Your comment on “${cardTitle}”`,
    text,
    setText,
    to,
    setTo,
    links,
    setLinks,
  });
  const keys = useSendKeys();
  const [uncertain, setUncertain] = useState<
    {
      key: string;
      content: SendContent;
      intent: number;
      reads: number;
      misses: number;
    }[]
  >([]);
  const failureAttempt = useRef<string | null>(null);
  const [recheckFailure, setRecheckFailure] = useState<{
    keys: string[];
    detail: string;
  } | null>(null);
  useEffect(() => {
    setRecheckFailure((previous) => {
      if (previous === null) return null;
      const keys = previous.keys.filter((key) =>
        uncertain.some((attempt) => attempt.key === key),
      );
      if (keys.length === previous.keys.length) return previous;
      return keys.length === 0 ? null : { ...previous, keys };
    });
  }, [uncertain]);
  const latest = useRef({
    text,
    to,
    files: files.map((file) => file.path),
    links: linksInText(text, links),
  });
  latest.current = {
    text,
    to,
    files: files.map((file) => file.path),
    links: linksInText(text, links),
  };
  const counts = useRef({ reads, misses });
  counts.current = { reads, misses };
  const [sending, setSending] = useState(false);
  const [failure, setFailure] = useState<SendFailure | null>(null);
  const inFlight = useRef(false);
  const sendable = threadReady && text.trim() !== "" && !sending;
  useEffect(() => {
    if (sending) return;
    const eligible = uncertain.filter(
      (attempt) => reads !== attempt.reads || misses !== attempt.misses,
    );
    if (eligible.length === 0) return;
    let current = true;
    void client.kanbanCard(cardId).then(
      (read) => {
        if (!current || inFlight.current) return;
        const card = read.free_card ?? read.card;
        const confirmed = eligible.flatMap((attempt) => {
          const nodeId = `hylla.work@main/comment/${attempt.key}`;
          const found = card?.comments.find(
            (comment) =>
              comment.id === nodeId && comment.body === attempt.content.text,
          );
          return found !== undefined &&
            keys.confirm(attempt.content, attempt.key)
            ? [{ attempt, nodeId: found.id }]
            : [];
        });
        const cleared = confirmed.find(({ attempt }) =>
          sameSendContent(latest.current, attempt.content),
        );
        if (cleared !== undefined) {
          draftSent();
          void board.sent();
          setText("");
          setFiles([]);
          setLinks([]);
        }
        const done = new Set(confirmed.map(({ attempt }) => attempt.key));
        const checked = new Set(eligible.map((attempt) => attempt.key));
        setRecheckFailure((previous) => {
          if (previous === null) return null;
          const keys = previous.keys.filter((key) => !checked.has(key));
          return keys.length === 0 ? null : { ...previous, keys };
        });
        setUncertain((held) =>
          held
            .filter((attempt) => !done.has(attempt.key))
            .map((attempt) =>
              checked.has(attempt.key)
                ? { ...attempt, reads, misses }
                : attempt,
            ),
        );
        if (
          failureAttempt.current !== null &&
          done.has(failureAttempt.current)
        ) {
          failureAttempt.current = null;
          setFailure(null);
        }
        for (const match of confirmed) {
          onSaved(
            match.nodeId,
            match.attempt.content.to,
            match.attempt.intent,
            match !== cleared,
          );
        }
      },
      (error: unknown) => {
        if (!current || inFlight.current) return;
        const detail = error instanceof Error ? error.message : String(error);
        setRecheckFailure({
          keys: eligible.map((attempt) => attempt.key),
          detail,
        });
      },
    );
    return () => {
      current = false;
    };
  }, [uncertain, reads, misses, sending, client, cardId]);
  const send = async (): Promise<void> => {
    if (inFlight.current || !sendable || board.gone) return;
    if (to.length === 0) return;
    inFlight.current = true;
    setSending(true);
    setFailure(null);
    const intent = onSending();
    const sentTo = [...to];
    const paths = files.map((f) => f.path);
    const sentLinks = linksInText(text, links);
    const content = { text, to: sentTo, files: paths, links: sentLinks };
    const startedCounts = { ...counts.current };
    const previousAttempt = uncertain.find((attempt) =>
      sameSendContent(attempt.content, content),
    );
    let attemptedKey: string | null = null;
    try {
      const nodeId = await keys.send(content, async (key) => {
        attemptedKey = key;
        return (
          await client.kanbanCardComment(
            cardId,
            key,
            text,
            sentTo,
            paths,
            [],
            sentLinks,
          )
        ).node_id;
      });
      setUncertain((held) =>
        held.filter((attempt) => attempt.key !== attemptedKey),
      );
      failureAttempt.current = null;
      draftSent();
      void board.sent();
      setText("");
      setFiles([]);
      setLinks([]);
      onSaved(nodeId, sentTo, intent);
    } catch (err) {
      const failed = sendFailure(err);
      const stillUncertain =
        previousAttempt !== undefined &&
        !(err instanceof HyllaClientError && err.body?.already_saved === true);
      setFailure(
        stillUncertain
          ? {
              ...failed,
              unsure: true,
              ...(!failed.unsure ? { retryRefused: failed.message } : {}),
            }
          : failed,
      );
      failureAttempt.current = attemptedKey;
      const key = attemptedKey;
      if (key !== null) {
        const attempt = previousAttempt ?? {
          key,
          content,
          intent,
          ...startedCounts,
        };
        setUncertain((held) => [
          ...held.filter((previous) => previous.key !== key),
          ...(failed.unsure || stillUncertain ? [attempt] : []),
        ]);
      }
    } finally {
      inFlight.current = false;
      setSending(false);
    }
  };
  return (
    <Composer
      client={client}
      testId="kanban-comment-form"
      sendKey={keys.filesKey}
      label="Comment"
      fold={dock.fold}
      dropRegion={dock.dropRegion}
      recipients={{ picked: to, choices, onChange: setTo }}
      boxRef={boxRef}
      text={text}
      setText={setText}
      files={files}
      setFiles={setFiles}
      filesLabel="Files sent with your comment"
      filesTestId="kanban-comment-files"
      sending={sending}
      sendable={sendable}
      heldWhy={board.gone ? CARD_DELETED_HELD : undefined}
      sendLabel={sending ? "Sending…" : "Send comment"}
      sendLabelShort={sending ? undefined : "Send"}
      onSend={() => void send()}
      previewOf="your comment"
      previewUnder={SECTION_LEVEL}
      maxLines={COMPOSER_MAX_LINES}
      linking={{ links, setLinks, cardId, cardTitle }}
      refused={
        (failure !== null ||
          recheckFailure !== null ||
          board.clash !== null ||
          notKept(board)) && (
          <>
            <DraftClashNotice draft={board} />
            <DraftNotKeptNotice draft={board} />
            {recheckFailure !== null &&
              (failure === null ||
                !recheckFailure.keys.includes(
                  failureAttempt.current ?? "",
                )) && (
                <Alert variant="destructive" data-tone="error">
                  <AlertTitle>Comment confirmation failed</AlertTitle>
                  <AlertDescription>
                    Hylla still cannot tell if an earlier comment was saved.{" "}
                    {recheckFailure.detail}
                  </AlertDescription>
                </Alert>
              )}
            {failure !== null && (
              <SendRefused
                what="Comment"
                failure={
                  recheckFailure !== null &&
                  recheckFailure.keys.includes(failureAttempt.current ?? "")
                    ? {
                        ...failure,
                        detail: [failure.detail, recheckFailure.detail]
                          .filter(Boolean)
                          .join("\n"),
                      }
                    : failure
                }
                onDismiss={() => setFailure(null)}
              />
            )}
          </>
        )
      }
      notices={<DraftUnreachedNotice draft={board} />}
    />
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
  threadLoaded: boolean,
  bodyIntent: RefObject<number>,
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
    if (known.current?.cardId !== cardId) {
      known.current = null;
      setArrivals(null);
      atEnd.current = true;
    }
    if (cardId === null || !threadLoaded) return;
    // A light card has no history yet. Only its first full thread is a baseline.
    if (known.current === null) {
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
    if (follow) revealInCard(entryIn(scroller, newest), { block: "nearest" });
  }, [cardId, othersKey, scroller, threadLoaded, bodyIntent]);
  useLayoutEffect(() => {
    // A held thread's temporary notice adds room, not a reader scroll.
    if (scroller !== null && card?.thread_stale !== true)
      atEnd.current = nearEnd(scroller);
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
    // Centred where it fits; taller than the thread's room, from its start,
    // so the reader lands on its first line rather than its middle.
    const tall =
      el != null &&
      scroller !== null &&
      el.offsetHeight > scroller.clientHeight;
    revealInCard(el, { block: tall ? "start" : "center" });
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

/**
 * The comment this reader just sent, brought into view once a board read
 * shows it: it lands at the thread's end, and the thread, its box shrinking
 * back and the keyboard going, would otherwise leave it out of sight. A frame
 * later, after the header has come back and the body has been scrolled to
 * keep its text in place (`useCardHeader`).
 *
 * @returns what is told the new comment's node id once it is saved
 */
function useOwnCommentInView(
  scroller: HTMLElement | null,
  cardId: string | null,
  bodyIntent: RefObject<number>,
): (nodeId: string) => void {
  const waiting = useRef<{
    nodeId: string;
    cardId: string | null;
    intent: number;
  } | null>(null);
  const frame = useRef<number | null>(null);
  useLayoutEffect(() => {
    const pending = waiting.current;
    if (pending === null) return;
    if (pending.cardId !== cardId || pending.intent !== bodyIntent.current) {
      waiting.current = null;
      return;
    }
    const el = entryIn(scroller, pending.nodeId);
    if (el === null) return;
    waiting.current = null;
    frame.current = requestAnimationFrame(() => {
      frame.current = null;
      if (pending.intent === bodyIntent.current && el.isConnected)
        revealInCard(el, { block: "nearest" });
    });
  });
  useLayoutEffect(() => {
    return () => {
      if (frame.current !== null) cancelAnimationFrame(frame.current);
    };
  }, [cardId]);
  return (nodeId) => {
    waiting.current = { nodeId, cardId, intent: bodyIntent.current };
  };
}

/**
 * What a card opens on (DL-613): its last comment; with none, its Details;
 * with neither, what else it holds, so it never opens with nothing showing.
 * Everything else starts folded. Held from the moment it opens: what arrives
 * later is new, and shows.
 */
export interface CardOpening {
  cardId: string;
  on: "comment" | "details" | "outcome" | "files" | null;
  lastComment: string | null;
  /** The comments that start folded: every one there at opening but the last. */
  folds: ReadonlySet<string>;
  /** The parts the card held as it opened; a part that comes later is new. */
  held: ReadonlySet<NonNullable<CardOpening["on"]>>;
}

/** Whether a part starts folded: held as the card opened, and not what it opened on. */
export function startsFolded(
  opening: CardOpening | null,
  part: NonNullable<CardOpening["on"]>,
): boolean {
  return (opening?.held.has(part) ?? false) && opening?.on !== part;
}

export function cardOpening(card: DetailCard): CardOpening {
  const ids = card.comments.map((c) => c.id);
  const lastComment = ids.length > 0 ? ids[ids.length - 1] : null;
  const board = isBoardCard(card);
  const held = new Set<NonNullable<CardOpening["on"]>>();
  if (lastComment !== null) held.add("comment");
  if (board && card.body.trim() !== "") held.add("details");
  // A run's card says "No outcome yet." where it has none.
  if (card.outcomes.length > 0 || !board) held.add("outcome");
  if ((card.attachments?.length ?? 0) > 0) held.add("files");
  const order = ["comment", "details", "outcome", "files"] as const;
  return {
    cardId: card.id,
    on: order.find((part) => held.has(part)) ?? null,
    lastComment,
    folds: new Set(ids.slice(0, -1)),
    held,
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
  "Its questions, replies, comments and outcomes go with it.";

/** One plain line counting what is on the card now. */
export function threadSummary(card: KanbanFreeCard): string {
  const open = card.questions.filter((q) => q.answers.length === 0).length;
  const answers = card.questions.reduce((n, q) => n + q.answers.length, 0);
  const parts: string[] = [];
  if (card.questions.length > 0) {
    const questions = counted(card.questions.length, "question", "questions");
    parts.push(open > 0 ? `${questions} (${open} still open)` : questions);
  }
  if (answers > 0) parts.push(counted(answers, "reply", "replies"));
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
type CardAction = "move" | "pin" | "archive" | "delete" | "nest";

/**
 * What each action's row says, and what the card's status line says while its
 * change is on its way: the ⋯ itself never changes, so the list hung on it
 * never moves.
 */
const ACTION_LABELS: Record<CardAction, { idle: string; busy: string }> = {
  move: { idle: "Move", busy: "Moving…" },
  pin: { idle: "Pin to top", busy: "Pinning…" },
  archive: { idle: "Archive…", busy: "Archiving…" },
  delete: { idle: "Delete…", busy: "Deleting…" },
  nest: { idle: "Put under a card…", busy: "Changing its parent…" },
};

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
  pin: "Pin refused",
  archive: "Archive refused",
  delete: "Delete refused",
  nest: "Parent not changed",
};

/**
 * The cards `card` may go under: every other board card except those already
 * under it at any depth, which would make a loop, in the board's order. A
 * stored loop, which no write makes, ends the walk.
 */
export function parentChoices(
  card: KanbanFreeCard,
  cards: readonly DetailCard[],
): KanbanFreeCard[] {
  const board = cards.filter(isBoardCard);
  const under = new Map<string, string[]>();
  for (const c of board) {
    if (c.parent === undefined) continue;
    under.set(c.parent, [...(under.get(c.parent) ?? []), c.id]);
  }
  const below = new Set<string>([card.id]);
  const todo = [card.id];
  while (todo.length > 0) {
    const at = todo.pop() as string;
    for (const child of under.get(at) ?? []) {
      if (below.has(child)) continue;
      below.add(child);
      todo.push(child);
    }
  }
  return board.filter((c) => !below.has(c.id));
}

/**
 * Where a board card sits among the others, said after its column: the card
 * it is under, and its sub-cards counted by column (DL-665 item 1). Nothing
 * when it has neither.
 */
function Family({
  card,
  boardCards,
  columns,
}: {
  card: KanbanFreeCard;
  boardCards: readonly DetailCard[];
  columns: readonly KanbanColumn[];
}): ReactElement | null {
  const board = boardCards.filter(isBoardCard);
  const parent =
    card.parent === undefined
      ? undefined
      : board.find((c) => c.id === card.parent);
  const counts = childCounts(
    columns,
    board.filter((c) => c.parent === card.id),
  );
  const total = counts.reduce((n, c) => n + c.count, 0);
  if (card.parent === undefined && total === 0) return null;
  return (
    <span data-card-family="">
      {card.parent !== undefined && (
        <> · under “{parent?.title ?? "a card not on the board"}”</>
      )}
      {total > 0 && (
        <>
          {" "}
          · {total} sub-card{total === 1 ? "" : "s"}:{" "}
          {counts.map((c) => `${c.count} in ${c.label}`).join(", ")}
        </>
      )}
    </span>
  );
}

/**
 * Immediate children only: each row opens the next level without squeezing
 * a deep chain into one view. With `onMove` a row's state chip opens the
 * list's ONE column picker for that row: a parent with hundreds of sub-cards
 * draws no select or column list per row, and the picker exists only while
 * it is open.
 */
function SubCardTree({
  card,
  boardCards,
  columns,
  kinds,
  onMove,
}: {
  card: KanbanFreeCard;
  boardCards: readonly DetailCard[];
  columns: readonly KanbanColumn[];
  kinds: readonly KanbanTag[];
  /** Moves a sub-card; `false` when the desktop left it where it was. */
  onMove?: (card: KanbanFreeCard, column: string) => Promise<boolean>;
}): ReactElement | null {
  const picker = useRef<SubCardPickerHandle | null>(null);
  const [moving, setMoving] = useState<ReadonlySet<string>>(() => new Set());
  const [failures, setFailures] = useState<ReadonlyMap<string, string>>(
    () => new Map(),
  );
  const board = boardCards.filter(isBoardCard);
  const move = async (child: KanbanFreeCard, column: string): Promise<void> => {
    if (onMove === undefined) return;
    const id = child.id;
    setMoving((s) => new Set(s).add(id));
    setFailures((f) => {
      const next = new Map(f);
      next.delete(id);
      return next;
    });
    const fail = (why: string) => setFailures((f) => new Map(f).set(id, why));
    try {
      if (!(await onMove(child, column)))
        fail("Card not moved. Its state has not changed.");
    } catch (error) {
      fail(error instanceof Error ? error.message : String(error));
    } finally {
      setMoving((s) => {
        const next = new Set(s);
        next.delete(id);
        return next;
      });
    }
  };
  const under = new Map<string, KanbanFreeCard[]>();
  for (const c of board) {
    if (c.parent === undefined) continue;
    under.set(c.parent, [...(under.get(c.parent) ?? []), c]);
  }
  const listed = new Set<string>([card.id]);
  const level = (parent: KanbanFreeCard): ReactElement | null => {
    const rows = (under.get(parent.id) ?? []).filter((c) => !listed.has(c.id));
    if (rows.length === 0) return null;
    for (const c of rows) listed.add(c.id);
    return (
      <ul
        aria-label={`Sub-cards of ${parent.title}`}
        className="flex flex-col gap-1 border-l-2 border-primary/40 pl-2"
      >
        {rows.map((c) => {
          const where = columnLabel(columns, c.column);
          const open = c.questions.filter((q) => q.answers.length === 0).length;
          return (
            <li key={c.id} className="flex flex-col gap-1">
              <SubCardRow
                openLabel={`Open ${c.title}, in ${where}${open > 0 ? `, ${open} open question${open === 1 ? "" : "s"}` : ""}`}
                card={c}
                columns={columns}
                kinds={kinds}
                onOpen={() => requestQuestion(c.id, "card")}
                onChangeState={
                  onMove && ((pressed) => picker.current?.open(c, pressed))
                }
                moving={moving.has(c.id)}
                moveFailure={failures.get(c.id) ?? null}
                title={c.title}
              >
                <div
                  data-tree-card={c.id}
                  className="h-auto min-h-(--touch-target) w-full flex-col items-start justify-start gap-0 whitespace-normal py-1 text-left"
                >
                  <span className="max-w-full text-small font-normal wrap-anywhere text-muted-foreground">
                    In {where}
                    {open > 0 && ` · ${open} open`}
                  </span>
                </div>
              </SubCardRow>
            </li>
          );
        })}
      </ul>
    );
  };
  const tree = level(card);
  if (tree === null) return null;
  return (
    <section
      data-testid="kanban-card-sub-cards"
      className="flex flex-col gap-1"
    >
      <h3 className="text-section">Sub-cards</h3>
      {tree}
      {onMove && (
        <SubCardPicker
          ref={picker}
          board={board}
          columns={columns}
          onPick={(child, column) => void move(child, column)}
        />
      )}
    </section>
  );
}

interface SubCardPickerHandle {
  open: (card: KanbanFreeCard, chip: HTMLButtonElement) => void;
}

/**
 * The sub-card list's one column picker. It keeps its own state, so opening
 * and closing it draws none of the list's rows again.
 */
function SubCardPicker({
  ref,
  board,
  columns,
  onPick,
}: {
  ref: Ref<SubCardPickerHandle>;
  board: readonly KanbanFreeCard[];
  columns: readonly KanbanColumn[];
  onPick: (card: KanbanFreeCard, column: string) => void;
}): ReactElement | null {
  // The card picked stays while the picker closes, so it still names it.
  const [picked, setPicked] = useState<KanbanFreeCard | null>(null);
  const [picking, setPicking] = useState(false);
  const chip = useRef<HTMLButtonElement | null>(null);
  useImperativeHandle(ref, () => ({
    open: (card, pressed) => {
      chip.current = pressed;
      setPicked(card);
      setPicking(true);
    },
  }));
  if (picked === null) return null;
  // The version the board holds now, should it have changed while the
  // picker was open: that is the card the person sees.
  const shown = board.find((c) => c.id === picked.id) ?? picked;
  return (
    <MoveToDialog
      open={picking}
      onOpenChange={setPicking}
      card={shown}
      columns={columns}
      back={chip}
      testId="kanban-sub-card-move-to"
      onPick={(column) => onPick(shown, column)}
    />
  );
}

/** The declared columns in declared order. */
function ordered(columns: readonly KanbanColumn[]): KanbanColumn[] {
  return [...columns].sort((a, b) => a.position - b.position);
}

/**
 * Every declared column in a window of its own, the card's own column ticked
 * and not offered: listed in a menu or beside it, they run off a phone's
 * screen. Closing it, by a choice or by Escape, puts focus back on `back`.
 */
function MoveToDialog({
  open,
  onOpenChange,
  card,
  columns,
  back,
  testId,
  onPick,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  card: Pick<KanbanFreeCard, "column" | "title">;
  columns: readonly KanbanColumn[];
  back: { readonly current: HTMLElement | null };
  testId: string;
  onPick: (column: string) => void;
}): ReactElement {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        data-testid={testId}
        // Only the list scrolls, and it can take focus to scroll.
        className="flex max-h-[92vh] flex-col overflow-hidden max-sm:max-w-[calc(100%-1rem)] max-sm:px-3"
        onCloseAutoFocus={(e) => {
          if (back.current?.isConnected) {
            e.preventDefault();
            back.current.focus();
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
          {ordered(columns).map((c) => {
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
                    onOpenChange(false);
                    onPick(c.name);
                  }}
                >
                  {here && (
                    <HugeiconsIcon icon={Tick02Icon} aria-hidden="true" />
                  )}
                  {columnLabel(columns, c.name)}
                </Button>
              </li>
            );
          })}
        </ul>
      </DialogContent>
    </Dialog>
  );
}

/**
 * What changes a board card's state, in the list the one "⋯" at the right of
 * the card's bar opens (DL-610 item 1): a move (one column left or right, or
 * to any declared column), Archive and Delete. Archive and delete each ask first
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
  boardCards,
  onMoved,
  onArchived,
  onDeleted,
  onTakingOff,
  onFailed,
  onWorking,
}: {
  card: KanbanFreeCard;
  columns: readonly KanbanColumn[];
  client: HyllaClient;
  /** Every card the board holds: where the card may go under. */
  boardCards: readonly DetailCard[];
  /**
   * The card moved, was pinned or changed parent; `outcome` is how the
   * desktop left it, `words` what to say, else where it went, and `parent`
   * the card it is under now (`null` for none) when that changed.
   */
  onMoved: (
    outcome: CardChangeOutcome,
    words?: string,
    parent?: string | null,
  ) => void;
  onArchived: (title: string) => void;
  onDeleted: (title: string) => void;
  /** Told while this reader's own archive or delete is on its way. */
  onTakingOff: (underway: boolean) => void;
  /** Told why a change was refused, and `null` as the next one is asked for. */
  onFailed: (failure: ActionFailure | null) => void;
  /** What a change on its way says ("Moving…"), and `null` once it ends. */
  onWorking: (words: string | null) => void;
}): ReactElement {
  const [working, setWorking] = useState<CardAction | null>(null);
  // The question last asked stays after it is answered: it is still drawn
  // while it closes, and must say what it asked, not the other question.
  const [asking, setAsking] = useState<{
    what: "archive" | "delete";
    card: KanbanFreeCard;
  } | null>(null);
  const [askOpen, setAskOpen] = useState(false);
  const [picking, setPicking] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [find, setFind] = useState("");
  const findId = useId();
  const actionsButton = useRef<HTMLButtonElement | null>(null);
  // The button whose question or list is open, for focus to go back to.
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
    onWorking(ACTION_LABELS[what].busy);
    onFailed(null);
    const takesOff = what === "archive" || what === "delete";
    if (takesOff) onTakingOff(true);
    try {
      await act();
    } catch (err) {
      if (takesOff) onTakingOff(false);
      onFailed({
        what,
        message: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setWorking(null);
      onWorking(null);
    }
  };
  // A card leaving the person's own column for one that is not is sent to
  // whom it names, so the move says so before and after (DL-720 item 2).
  const ownColumn = (name: string) =>
    columns.some((c) => c.name === name && c.private === true);
  const sends = (to: string) => ownColumn(card.column) && !ownColumn(to);
  const whoGets = sentTo(card);
  const moveLabel = (way: "left" | "right", to: KanbanColumn): string =>
    sends(to.name)
      ? `Send to ${label(to)}: ${
          whoGets.length === 0
            ? "no one picked yet"
            : `goes to ${namesInWords(whoGets)}`
        }`
      : `Move ${way} to ${label(to)}`;
  const move = (column: string) =>
    void run("move", async () => {
      const outcome = await client.kanbanCardMove(
        card.id,
        card.version,
        column,
      );
      onMoved(
        outcome,
        sends(column)
          ? `Sent to ${namesInWords(whoGets)}. It is in ${columnLabel(columns, outcome.column)} now.`
          : undefined,
      );
    });
  // Pinning keeps the card at the top of its column, and nowhere else
  // (DL-619 item 3).
  const pinned = card.pinned === true;
  const pin = () =>
    void run("pin", async () => {
      const outcome = await client.kanbanCardPin(
        card.id,
        card.version,
        !pinned,
      );
      onMoved(
        outcome,
        pinned
          ? "Unpinned."
          : `Pinned to the top of ${columnLabel(columns, outcome.column)}.`,
      );
    });
  // Only the parent link changes; the card stays in its column (DL-665
  // item 3).
  const parent =
    card.parent === undefined
      ? null
      : (boardCards.filter(isBoardCard).find((c) => c.id === card.parent) ??
        null);
  const reparent = (to: KanbanFreeCard | null) =>
    void run("nest", async () => {
      const outcome = await client.kanbanCardReparent(
        card.id,
        card.version,
        to === null ? null : to.id,
      );
      onMoved(
        outcome,
        to === null
          ? `Taken out from under “${parent?.title ?? "its parent"}”.`
          : `Put under “${to.title}”.`,
        to === null ? null : to.id,
      );
    });
  const choices = parentChoices(card, boardCards);
  const words = find.trim().toLowerCase();
  const found =
    words === ""
      ? choices
      : choices.filter((c) => c.title.toLowerCase().includes(words));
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
  // Where focus goes back to once a question or the column list closes: the
  // button that opened it.
  const ask = (
    what: "archive" | "delete",
    from: HTMLButtonElement | null,
  ): void => {
    trigger.current = from;
    setAsking({ what, card });
    setAskOpen(true);
  };
  // The moves, the list's first rows. `from` is the button the list hangs
  // on, for focus to go back to once the column list closes.
  const moves = (from: { current: HTMLButtonElement | null }) => (
    <>
      <DropdownMenuItem
        disabled={left === null}
        onSelect={() => left !== null && move(left.name)}
      >
        <HugeiconsIcon icon={MoveLeftIcon} aria-hidden="true" />
        {left === null ? "Move left" : moveLabel("left", left)}
      </DropdownMenuItem>
      <DropdownMenuItem
        disabled={right === null}
        onSelect={() => right !== null && move(right.name)}
      >
        <HugeiconsIcon icon={MoveRightIcon} aria-hidden="true" />
        {right === null ? "Move right" : moveLabel("right", right)}
      </DropdownMenuItem>
      {/* Every declared column, in a window of its own: listed in the
          menu or beside it, they run off a phone's screen. */}
      <DropdownMenuItem
        disabled={declared.length === 0}
        onSelect={() => {
          trigger.current = from.current;
          setPicking(true);
        }}
      >
        <HugeiconsIcon icon={MoveToIcon} aria-hidden="true" />
        Move to…
      </DropdownMenuItem>
    </>
  );
  return (
    <>
      {/* ONE "⋯" at the bar's right on every size (DL-610 item 1): the
          title keeps the rest of its line. Not modal: the column list and
          the questions it opens take focus from it cleanly. */}
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button
            variant="ghost"
            size="icon-touch"
            disabled={busy}
            ref={actionsButton}
            aria-label="Card actions"
            data-testid="kanban-card-actions-open"
          >
            <HugeiconsIcon icon={MoreHorizontalIcon} aria-hidden="true" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align="end"
          className="w-auto min-w-56"
          data-testid="kanban-card-actions-menu"
        >
          {moves(actionsButton)}
          <DropdownMenuItem onSelect={pin}>
            <HugeiconsIcon
              icon={pinned ? PinOffIcon : PinIcon}
              aria-hidden="true"
            />
            {pinned ? "Unpin" : ACTION_LABELS.pin.idle}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            data-testid="kanban-card-parent-choose"
            onSelect={() => {
              trigger.current = actionsButton.current;
              setFind("");
              setChoosing(true);
            }}
          >
            <HugeiconsIcon icon={HierarchySquare02Icon} aria-hidden="true" />
            {ACTION_LABELS.nest.idle}
          </DropdownMenuItem>
          {card.parent !== undefined && (
            <DropdownMenuItem
              data-testid="kanban-card-parent-detach"
              onSelect={() => reparent(null)}
            >
              <HugeiconsIcon icon={Unlink02Icon} aria-hidden="true" />
              <span className="min-w-0 wrap-anywhere">
                Take out from under “{parent?.title ?? "its parent"}”
              </span>
            </DropdownMenuItem>
          )}
          <DropdownMenuSeparator />
          <DropdownMenuItem
            onSelect={() => ask("archive", actionsButton.current)}
          >
            <HugeiconsIcon icon={Archive02Icon} aria-hidden="true" />
            {ACTION_LABELS.archive.idle}
          </DropdownMenuItem>
          <DropdownMenuItem
            variant="destructive"
            onSelect={() => ask("delete", actionsButton.current)}
          >
            <HugeiconsIcon icon={Delete02Icon} aria-hidden="true" />
            {ACTION_LABELS.delete.idle}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <MoveToDialog
        open={picking}
        onOpenChange={setPicking}
        card={card}
        columns={columns}
        back={trigger}
        testId="kanban-card-move-to"
        onPick={move}
      />
      <Dialog open={choosing} onOpenChange={setChoosing}>
        <DialogContent
          data-testid="kanban-card-parent-pick"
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
              Put “{card.title}” under
            </DialogTitle>
            <DialogDescription>
              It stays in {columnLabel(columns, card.column)}.
              <br />
              {parent === null
                ? "It is under no card now."
                : `It is under “${parent.title}” now.`}
            </DialogDescription>
          </DialogHeader>
          <label htmlFor={findId} className="shrink-0 text-body">
            Find a card
          </label>
          <Input
            id={findId}
            value={find}
            autoComplete="off"
            onChange={(e) => setFind(e.target.value)}
            className="shrink-0"
          />
          {found.length === 0 ? (
            <p role="status" className="text-body text-muted-foreground">
              {choices.length === 0
                ? "No other card can hold it."
                : "No card has those words in its title."}
            </p>
          ) : (
            <ul
              aria-label="Cards"
              className="flex min-h-0 flex-col gap-1 overflow-y-auto"
            >
              {found.map((c) => {
                const here = c.id === card.parent;
                return (
                  <li key={c.id}>
                    <Button
                      type="button"
                      variant={here ? "secondary" : "ghost"}
                      size="touch"
                      disabled={here}
                      aria-current={here ? "true" : undefined}
                      data-parent-choice={c.id}
                      className="h-auto min-h-(--touch-target) w-full flex-col items-start justify-start gap-0 whitespace-normal py-1 text-left"
                      onClick={() => {
                        setChoosing(false);
                        reparent(c);
                      }}
                    >
                      <span className="flex max-w-full items-start gap-1">
                        {here && (
                          <HugeiconsIcon
                            icon={Tick02Icon}
                            aria-hidden="true"
                            className="mt-1 shrink-0"
                          />
                        )}
                        <span className="min-w-0 wrap-anywhere">{c.title}</span>
                      </span>
                      <span className="text-small font-normal text-muted-foreground">
                        In {columnLabel(columns, c.column)}
                      </span>
                    </Button>
                  </li>
                );
              })}
            </ul>
          )}
        </DialogContent>
      </Dialog>
      <AlertDialog
        open={askOpen}
        onOpenChange={(open) => !open && setAskOpen(false)}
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
            // Back to the button that asked, where the reader was.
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
              where iOS puts it, and the filled one of the two. The
              action is outlined above it, so the button the eye lands on
              first is never the one that acts. The wider gap keeps a thumb
              that falls short of Cancel off it. Bold too: the safe choice
              is the heavier one, at the same size. */}
          <AlertDialogFooter className="gap-4 sm:gap-2">
            <AlertDialogCancel
              data-ask-cancel
              variant="default"
              size="touch"
              className="font-bold"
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
        // Shown as plain words, never rendered, so a link is its label.
        headline: plainWords(questionText(question).headline),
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
 * Kept text no box shows: text whose question the card no longer holds, and
 * text left on a question that closed with other words, unless the pinned
 * box is replying to that question. Text typed for an open question waits in
 * its own draft until that question's Reply brings it back. Empty when the
 * store could not be read: there is then no text to show.
 */
export function keptOutsideTheBox(
  card: DetailCard,
  replyingTo: string | null,
): KeptText[] {
  const closed = new Set(
    card.questions.filter((q) => q.answers.length > 0).map((q) => q.id),
  );
  return (
    keptOn(card)?.filter(
      (k) =>
        k.questionId !== replyingTo &&
        (k.headline === null || closed.has(k.questionId)),
    ) ?? []
  );
}

/**
 * Kept text, each in a box that is read-only and never disabled, so it can
 * be selected and copied by hand where the clipboard refuses.
 *
 * @param onDiscard throws text away; without it the list only shows and
 *   copies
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
          <p className="text-body break-words">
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
            {onDiscard !== undefined && (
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
  // A comment typed stays in its own box, which stays open under this.
  const commented =
    open && readFieldDraft(commentDraftKey(card.id)).trim() !== "";
  // A store that could not be asked has not said anything was typed either.
  // An empty one says what is kept, not what was typed: an answer that was
  // sent and saved leaves nothing kept.
  const said =
    kept === null
      ? "Hylla could not check for text you typed."
      : kept.length === 0 && !commented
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
            className="font-bold"
          >
            Keep it open
          </AlertDialogCancel>
          <AlertDialogAction variant="outline" size="touch" onClick={onClose}>
            Close card
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

/**
 * What the pinned box writes: a question's id to reply to it, or `null` for
 * a comment, on the card and under the push it was shown for.
 */
interface BoxOn {
  cardId: string;
  linkedTo: string | null;
  questionId: string | null;
}

/**
 * The question the pinned box replies to, or `null` for a comment.
 *
 * What the reader picked holds while it still takes a reply. Else the box
 * stays on what it was showing, so a board read never moves it from under
 * what is being typed: a question while it takes a reply, a comment while it
 * holds text. Else the question a push named; else the first open question,
 * since a question is why the reader is here. A question this reader has
 * sent a reply to takes no other, and one that closed while text was kept
 * for it still shows that text in the box.
 */
function replyTarget(
  card: DetailCard,
  picked: BoxOn | null,
  shown: BoxOn | null,
  linked: string | null,
  sent: Readonly<Record<string, KanbanEntry>>,
): KanbanQuestion | null {
  const open = (q: KanbanQuestion) =>
    !q.error && q.answers.length === 0 && !(q.id in sent);
  const takes = (q: KanbanQuestion | undefined): q is KanbanQuestion =>
    q !== undefined &&
    !q.error &&
    (open(q) || strandedOn(q, readFieldDraft(answerDraftKey(card.id, q.id))));
  const find = (id: string) => card.questions.find((q) => q.id === id);
  const here = (on: BoxOn | null): on is BoxOn =>
    on !== null && on.cardId === card.id && on.linkedTo === linked;
  if (here(picked)) {
    if (picked.questionId === null) return null;
    const q = find(picked.questionId);
    if (takes(q)) return q;
  }
  if (here(shown)) {
    if (shown.questionId === null) {
      if (readFieldDraft(commentDraftKey(card.id)).trim() !== "") return null;
    } else {
      const q = find(shown.questionId);
      if (takes(q)) return q;
    }
  }
  const named = linked === null ? undefined : find(linked);
  if (takes(named)) return named;
  return card.questions.find(open) ?? null;
}

/** A turn on the phone from one of the card's files to another (DL-662). */
interface Turn {
  /** The card's files as listed when the person turned. */
  files: readonly KanbanAttachment[];
  /** The control turned with, owed focus once the file opens. */
  focus: string | undefined;
  /** Tells the file turned from that this turn is over. */
  over: () => void;
  /** The open this turn asked for, so ending it ends only that open. */
  opening: Opening;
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
 * @param loadFailed why the board cannot be read now, said at the top of the
 *   card's scrolling part; null where the read is fine or where the link's
 *   own band already says so
 * @param feedFailed the same for the workflow runs feed
 * @param focusQuestionId the question or comment a tapped push opened; focus
 *   lands on it
 */
export function KanbanCardDetail({
  card,
  threadLoaded = true,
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
  loadFailed = null,
  feedFailed = null,
  writesOff = null,
  focusQuestionId = null,
  columns = NO_COLUMNS,
  kinds = [],
  person = null,
  recipientsDefault = NO_NAMES,
  participants = NO_NAMES,
  aliases = NO_ALIASES,
  boardCards = NO_CARDS,
  barEnd,
}: {
  /** Every card the board holds, to name a link to another card by. */
  boardCards?: readonly DetailCard[];
  /**
   * Why no change can be made now (the computer cannot be reached); null
   * when changes can be made. Said in the reply box's place, and every
   * change on the card is switched off, never left to fail on a press.
   */
  writesOff?: string | null;
  card: DetailCard | null;
  /** True once the full thread, not just the board's light card, is held. */
  threadLoaded?: boolean;
  gone?: boolean;
  /** What the view offers, at the end of the card's one bar (DL-607). */
  barEnd?: ReactNode;
  /** The board's declared columns, for the words the card's column shows by. */
  columns?: readonly KanbanColumn[];
  kinds?: readonly KanbanTag[];
  /**
   * Who the desktop writes this reader's comments and replies as, from the
   * board read; `null` where it names no one.
   */
  person?: string | null;
  /** Who what the reader writes goes to unless they pick otherwise. */
  recipientsDefault?: readonly string[];
  /** Everyone else the reader may address on any card. */
  participants?: readonly string[];
  /** Older names and the current name each means. */
  aliases?: Aliases;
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
  loadFailed?: string | null;
  feedFailed?: string | null;
  focusQuestionId?: string | null;
}): ReactElement | null {
  // The pinned box's text box, whichever question or comment it is on.
  const dockBox = useRef<HTMLTextAreaElement | null>(null);
  const statusRef = useRef<HTMLParagraphElement>(null);
  const recipientsTrigger = useRef<HTMLButtonElement>(null);
  const recipientsFocus = useRef<{ cardId: string; version: string } | null>(
    null,
  );
  const recipientsVersion =
    card !== null && isBoardCard(card) ? card.version : null;
  useLayoutEffect(() => {
    const pending = recipientsFocus.current;
    if (pending === null) return;
    if (pending.cardId !== card?.id) {
      recipientsFocus.current = null;
      return;
    }
    if (pending.version !== recipientsVersion) return;
    recipientsFocus.current = null;
    // The saved version replaces the dialog's old return target. A poll
    // must not take focus from another control the reader has since chosen.
    if (document.activeElement === document.body) {
      recipientsTrigger.current?.focus({ preventScroll: true });
    }
  }, [card?.id, recipientsVersion]);
  const titleId = useId();
  const titleTypingField = useRef<HTMLElement | null>(null);
  const titlePressHidden = useRef<boolean | null>(null);
  const detailsId = useId();
  const writesOffId = useId();
  // Keyed by card: a message belongs to the card it was sent from.
  const [saved, setSaved] = useState<{ cardId: string; text: string } | null>(
    null,
  );
  const board = card !== null && isBoardCard(card);
  const savedText =
    saved !== null && saved.cardId === card?.id ? saved.text : null;
  const cardId = card?.id ?? null;
  // One store per open card: its blobs are released when the card closes.
  const [store, setStore] = useState<AttachmentStore | null>(null);
  const [opening, setOpening] = useState<Opening | null>(null);
  // On the phone: the card's files as listed when the person turned from one
  // of them, and the control turned with, while the file turned to opens
  // (DL-662).
  const turning = useRef<Turn | null>(null);
  const endTurn = (): void => {
    const turn = turning.current;
    turning.current = null;
    turn?.over();
  };
  // The files this card opened on the phone, each with its card. Unlinked
  // from the card when it closes: a way through the files of a card no
  // longer open would lead nowhere.
  const cardLinks = useRef(new Map<string, LinkedFile>());
  // A linked file's pinned lines, previewed or full size.
  const [linked, setLinked] = useState<{
    opening: LinkedFileOpening;
    view: "preview" | "full";
  } | null>(null);
  // Counts the person's answers to "trust this file?" while the card is open.
  const [answers, setAnswers] = useState(0);
  useEffect(() => {
    setOpening(null);
    setLinked(null);
    // A turn on another card, or none: over either way.
    const ended = turning.current;
    turning.current = null;
    ended?.over();
    if (cardId === null) return;
    const opened = createAttachmentStore(client);
    setStore(opened);
    const links = cardLinks.current;
    return () => {
      const left = turning.current;
      turning.current = null;
      left?.over();
      opened.dispose();
      setStore((s) => (s === opened ? null : s));
      for (const [path, l] of links) {
        if (fileLinkedAt(path) === l) {
          linkFile(path, {
            mediaType: l.mediaType,
            read: l.read,
            attachment: l.attachment,
            cardId: l.cardId,
          });
        }
      }
      links.clear();
    };
  }, [client, cardId]);
  // A file of this card shown without it, as after a relaunch, is linked to
  // it again once it opens: the file turns through the card's files again,
  // with Mark up, and back from it is this card (DL-662, DL-664).
  const relinkRef = useRef<
    ((path: string, a: KanbanAttachment) => void) | null
  >(null);

  // What this reader sent from a card, by question (`QuestionItem`). Keyed by
  // card, as the message above is.
  const [sentFrom, setSentFrom] = useState<{
    cardId: string;
    by: Record<string, SentReply>;
  } | null>(null);
  const sent =
    sentFrom !== null && sentFrom.cardId === card?.id ? sentFrom.by : NONE_SENT;

  // What the reader picked for the pinned box with a Reply or "Comment
  // instead", and what it showed at the last render. Each is held with the
  // card and the push it came under: a new card, or a push naming a
  // question, starts from what they name. Refs, so no board read is needed
  // to keep the box where it is, and a render is asked for whenever one is
  // set by hand.
  const picked = useRef<BoxOn | null>(null);
  const shownOn = useRef<BoxOn | null>(null);
  const [, setRedraw] = useState(0);
  // The pinned box starts folded: nothing on a card is open until the person
  // opens it (DL-605 item 3). A Reply or a Respond opens it, and on the
  // desktop a tapped push does too.
  // Held per card and per push, so a card, or a push naming a question,
  // starts from its own default in the very render it arrives in, and focus
  // can land in the box a push opened.
  const foldKey = `${cardId ?? ""}\n${focusQuestionId ?? ""}`;
  const [foldHeld, setFoldHeld] = useState<{
    key: string;
    folded: boolean;
  } | null>(null);
  // A card opened again, after another or after the board, starts from its
  // default too: what the person opened stays open only while it is shown.
  const [foldFor, setFoldFor] = useState(cardId);
  if (foldFor !== cardId) {
    setFoldFor(cardId);
    setFoldHeld(null);
  }
  // On a phone it starts folded always, a push included (DL-610 item 4): an
  // open box there takes the screen the named question needs to be seen.
  const folded =
    foldHeld?.key === foldKey
      ? foldHeld.folded
      : focusQuestionId === null || isPhoneBuild();
  const setFolded = (next: boolean): void =>
    setFoldHeld({ key: foldKey, folded: next });
  const replyTo =
    card === null
      ? null
      : replyTarget(
          card,
          picked.current,
          shownOn.current,
          focusQuestionId,
          sent,
        );
  useLayoutEffect(() => {
    shownOn.current =
      card === null
        ? null
        : {
            cardId: card.id,
            linkedTo: focusQuestionId,
            questionId: replyTo?.id ?? null,
          };
  });
  // Who the comment box addresses, once the reader or a Respond changed it
  // from the default: kept on the device with its card's comment, so another
  // card starts afresh and this one keeps it however the board is redrawn.
  const [, redrawTo] = useState(0);
  // `on` is the card as the pick was made on it: what it had seen then.
  const setCommentTo = (
    on: NonNullable<typeof card>,
    names: string[] | null,
  ): void => {
    keepRecipients(commentToKey(on.id), names, lastRecipientsChange(on));
    redrawTo((n) => n + 1);
  };
  /**
   * Puts the pinned box on `questionId`, or on a comment when `null`; `to`
   * addresses that comment, as Respond and Respond all do.
   */
  const pick = (questionId: string | null, to?: string[]): void => {
    if (card === null) return;
    picked.current = { cardId: card.id, linkedTo: focusQuestionId, questionId };
    // Rendered before focus moves, inside the press: iOS raises the keyboard
    // only for focus given while the finger's press is still being handled.
    flushSync(() => {
      if (to !== undefined) setCommentTo(card, to);
      setRedraw((n) => n + 1);
      setFolded(false);
    });
    if (dockBox.current !== null) focusComposerBox(dockBox.current);
  };
  const writers = card?.writers ?? NO_NAMES;
  const names = useMemo(
    () => ({ defaults: recipientsDefault, participants, aliases }),
    [recipientsDefault, participants, aliases],
  );
  const choices = recipientChoices(names, writers, person);
  const kept = card === null ? null : readKept(commentToKey(card.id));
  // A reply on a board card starts with the card's own recipients (card
  // 98ade94c item 4); a run's step card names no one, so its replies start
  // from the board's defaults. Until the card's history is here, who is off
  // it is not known: the box names no one, and Send waits for the thread.
  const startTo: readonly string[] =
    card !== null && isBoardCard(card)
      ? cardRecipients(card, person, aliases)
      : (defaultRecipients(names, person, card) ?? NO_NAMES);
  const commentRecipients: readonly string[] =
    kept === null ? startTo : (keptOnCard(kept, names, card) ?? kept.names);
  // Only on what someone else wrote: the reader does not respond to themself.
  // A desktop that names no reader cannot say which entries are someone
  // else's, nor leave the reader out of Respond all, so it offers neither.
  const respond = (entry: KanbanEntry): Respond | undefined => {
    if (person === null || entry.author === person) return undefined;
    const all = respondAllTo(writers, person, names);
    // The box opening takes room from the thread: what is answered stays
    // in sight above it.
    const unavailable = card?.thread_stale === true;
    const answer = (to: string[]) => {
      if (unavailable) return;
      pick(null, to);
      revealInCard(entryIn(cardBody, entry.id), { block: "nearest" });
    };
    return {
      unavailable,
      one: () => answer(respondTo(entry.author, names)),
      all: respondAllDiffers(writers, entry.author, person, names)
        ? { names: all, run: () => answer(all) }
        : undefined,
    };
  };
  const dock = (commentInstead?: () => void): DockShape => ({
    fold: {
      folded,
      onToggle: () => setFolded(!folded),
      what: DOCK_WHAT,
    },
    commentInstead,
    // A discard changes only the device's store, which no render watches.
    release: () => {
      picked.current = null;
      shownOn.current = null;
      setRedraw((n) => n + 1);
    },
    dropRegion: panel,
  });

  // A tap naming another question on the card already open: no open event
  // fires, so focus moves here. The box already replies to it.
  const cardOpen = card !== null;
  useEffect(() => {
    if (cardOpen && threadLoaded && focusQuestionId !== null)
      focusLinkedQuestion(focusQuestionId, dockBox.current);
  }, [cardOpen, focusQuestionId]);
  const answered = (
    cardId: string,
    questionId: string,
    outcome: CardAnswerOutcome,
    text: string,
    to: string[],
    intent: number,
    said?: string,
  ): void => {
    setSaved({ cardId, text: said ?? answeredMessage(outcome) });
    setSentFrom((was) => ({
      cardId,
      by: {
        ...(was?.cardId === cardId ? was.by : NONE_SENT),
        [questionId]: {
          id: outcome.answer_id,
          intent,
          // As the board will name it. A desktop too old to say who that
          // is names no one, and the reply is still the reader's own.
          author: person ?? "You",
          body: text,
          to,
          receipts: [],
        },
      },
    }));
    // The reply box just left the page; keep focus where the result is said.
    statusRef.current?.focus({ preventScroll: bodyIntent.current !== 0 });
    onAnswered();
  };

  const cardFiles = card?.attachments ?? [];
  const openLink = useMemo(
    () =>
      card === null
        ? null
        : linkOpener(card, (opening) => setLinked({ opening, view: "full" })),
    [card],
  );
  // Space previews like Finder on the desktop; the phone opens by a tap.
  const previewLink = useMemo(
    () =>
      card === null || isPhoneBuild()
        ? null
        : linkPreviewer(card, (opening) =>
            setLinked({ opening, view: "preview" }),
          ),
    [card],
  );
  const linkStatus = useLinkStatus(client, card);
  const linkRows = useMemo<LinkRowHost | null>(
    () =>
      card === null ? null : { card, board: boardCards, status: linkStatus },
    [card, boardCards, linkStatus],
  );
  const workingFolder = useWorkingFolder((s) => s.folder);
  // The project files are said from: where new ones are saved, else the
  // folder being worked in.
  const [place] = useAttachmentPlace(client, workingFolder);
  const project = place.kind === "ready" ? place.place.project : workingFolder;
  // A discard changes only the device's store, which no render watches: the
  // questions whose text this reader threw away are held here to leave it out.
  const [discarded, setDiscarded] = useState<string[]>([]);
  const orphaned =
    card === null
      ? []
      : keptOutsideTheBox(card, replyTo?.id ?? null).filter(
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
  // A change the reader asked for, while it is on its way ("Moving…").
  const [actionUnderway, setActionUnderway] = useState<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new card starts untold.
  useEffect(() => {
    setKeptId(null);
    setTakingOff(false);
    setActionFailure(null);
    setActionUnderway(null);
  }, [cardId]);
  // The changes the desktop answered, shown until the board's next read holds
  // them: the card as the last one left it, so its status and the next change
  // are right. A board read formed before the last change can land after it,
  // so one that shows a version these changes passed through is older than
  // the last, and is not shown.
  const [moved, setMoved] = useState<{
    /** Every board version the changes went on from, oldest first. */
    passed: readonly string[];
    outcome: CardChangeOutcome;
    /** The card it went under, `null` for none; absent when unchanged. */
    parent?: string | null;
    pinned?: boolean;
  } | null>(null);
  const keeps =
    card !== null &&
    isBoardCard(card) &&
    moved !== null &&
    moved.outcome.card_id === card.id &&
    moved.passed.includes(card.version);
  // Any other version wins at once: the board holds the last change, or
  // another writer changed the card since.
  if (moved !== null && card !== null && !keeps) setMoved(null);
  const shownCard: DetailCard | null =
    keeps && card !== null && isBoardCard(card) && moved !== null
      ? {
          ...card,
          version: moved.outcome.version,
          column: moved.outcome.column,
          pinned: moved.pinned ?? card.pinned,
          parent:
            moved.parent === undefined
              ? card.parent
              : (moved.parent ?? undefined),
        }
      : card;
  const afterMove = (
    outcome: CardChangeOutcome,
    words?: string,
    parent?: string | null,
  ): void => {
    if (card === null || !isBoardCard(card)) return;
    setActionFailure(null);
    // The card the change was made on: the last kept change's, while the
    // board still shows a version it passed.
    const before = keeps ? moved : null;
    setMoved({
      passed: [
        ...(before?.passed ?? [card.version]),
        ...(before === null ? [] : [before.outcome.version]),
      ],
      outcome,
      parent: parent !== undefined ? parent : before?.parent,
      pinned: outcome.pinned ?? before?.pinned,
    });
    setSaved({
      cardId: card.id,
      text: words ?? `Moved to ${columnLabel(columns, outcome.column)}.`,
    });
    onMoved();
  };
  // Whether the card still holds a question this reader could answer.
  const answerable =
    card?.questions.some(
      (q) => !q.error && q.answers.length === 0 && !(q.id in sent),
    ) ?? false;
  // Back on the board, as an unarchive puts it: a later leaving is told anew.
  useEffect(() => {
    if (!gone) setKeptId(null);
  }, [gone]);

  // Re-decided when the keyboard or a turn resizes the panel, and when the
  // card's header or answer box may have changed.
  const [panel, setPanel] = useState<HTMLElement | null>(null);
  // After every render: the card lists its files only once they are drawn,
  // and the order they are drawn in is the order the file turns through.
  useEffect(() => {
    if (card === null || panel === null || !isPhoneBuild()) return;
    const waiting = filesOfCard(card.id).filter(
      ([, l]) => l.card === undefined,
    );
    if (waiting.length === 0) return;
    const listed = filesAsListed(panel, everyFile(card));
    if (listed.length === 0) return;
    for (const [path, l] of waiting) {
      const id = l.attachment?.attachment_id;
      const a = listed.find((f) => f.attachment_id === id);
      if (a !== undefined) relinkRef.current?.(path, a);
    }
  });
  const [cardBody, setCardBody] = useState<HTMLDivElement | null>(null);
  // Native capture runs before a fold or selection handler, without a render
  // that could disturb the browser's own text selection.
  const bodyIntent = useRef(0);
  useLayoutEffect(() => {
    bodyIntent.current = 0;
    if (cardBody === null) return;
    const intend = () => {
      cardScrolls.delete(cardBody);
      bodyIntent.current += 1;
    };
    const measure = () => ({
      top: cardBody.scrollTop,
      height: cardBody.clientHeight,
      total: cardBody.scrollHeight,
    });
    let before = measure();
    const onScroll = () => {
      const now = measure();
      const own = cardScrolls.get(cardBody);
      const clamped = Math.max(0, Math.min(before.top, now.total - now.height));
      const mechanical =
        (now.height !== before.height || now.total !== before.total) &&
        now.top === clamped;
      if (
        now.top !== before.top &&
        !mechanical &&
        own?.active !== true &&
        now.top !== own?.top
      )
        intend();
      before = now;
    };
    cardBody.addEventListener("scroll", onScroll, { capture: true });
    const events = ["pointerdown", "wheel", "touchstart", "keydown"] as const;
    for (const event of events)
      cardBody.addEventListener(event, intend, {
        capture: true,
        passive: true,
      });
    return () => {
      cardBody.removeEventListener("scroll", onScroll, { capture: true });
      cardScrolls.delete(cardBody);
      for (const event of events)
        cardBody.removeEventListener(event, intend, { capture: true });
    };
  }, [cardBody, cardId]);
  // Said on the card's status line, as its other news is.
  const arriving = useArrivingComments(
    card,
    cardBody,
    threadLoaded,
    bodyIntent,
    (cardId, text) => setSaved({ cardId, text }),
  );
  const keepInView = useOwnCommentInView(cardBody, cardId, bodyIntent);
  // Decided once per card shown; closed and opened again, decided afresh.
  const [openedAs, setOpenedAs] = useState<CardOpening | null>(null);
  let openOn = openedAs;
  if (openedAs !== null && openedAs.cardId !== cardId) {
    openOn = null;
    setOpenedAs(null);
  }
  if (card !== null && threadLoaded && openOn === null) {
    openOn = cardOpening(card);
    setOpenedAs(openOn);
  }
  // The card opens with its last comment in sight, unless a push named a
  // question, which then takes the reader's eye.
  const broughtFor = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (openOn === null || cardBody === null) {
      broughtFor.current = null;
      return;
    }
    if (!threadLoaded || broughtFor.current === openOn.cardId) return;
    broughtFor.current = openOn.cardId;
    if (
      bodyIntent.current !== 0 ||
      focusQuestionId !== null ||
      openOn.lastComment === null
    )
      return;
    const el = entryIn(cardBody, openOn.lastComment);
    // Taller than the thread's room, from its start, so its first line shows.
    const tall = el !== null && el.offsetHeight > cardBody.clientHeight;
    revealInCard(el, { block: tall ? "start" : "nearest" });
  });
  const replyQuestionId = replyTo?.id ?? null;
  useEffect(() => {
    const dock = panel?.querySelector<HTMLElement>("[data-card-dock]");
    if (
      cardBody === null ||
      dock == null ||
      typeof ResizeObserver === "undefined"
    )
      return;
    const heading =
      replyQuestionId === null
        ? null
        : ([...cardBody.querySelectorAll<HTMLElement>("[data-question-id]")]
            .find((el) => el.dataset.questionId === replyQuestionId)
            ?.querySelector("h3") ?? null);
    const measure = () => {
      const body = cardBody.getBoundingClientRect();
      const question = heading?.getBoundingClientRect();
      return {
        height: cardBody.clientHeight,
        scrollTop: cardBody.scrollTop,
        dockHeight: dock.getBoundingClientRect().height,
        questionVisible:
          question !== undefined &&
          question.height > 0 &&
          question.top >= body.top - 0.5 &&
          question.bottom <= body.bottom + 0.5,
        atEnd:
          cardBody.scrollHeight - cardBody.scrollTop - cardBody.clientHeight <=
          1,
      };
    };
    let before = measure();
    // Where this keeper last scrolled the thread to, while nothing else has
    // scrolled it and the reader has not touched it since.
    let kept: { top: number; intent: number } | null = null;
    const onScroll = () => {
      if (cardBody.scrollTop !== kept?.top) kept = null;
      // A resize can dispatch a scroll before its observer reports it.
      if (cardBody.clientHeight === before.height) before = measure();
    };
    const observer = new ResizeObserver(() => {
      const now = measure();
      const clampedTop = Math.max(
        0,
        Math.min(before.scrollTop, cardBody.scrollHeight - now.height),
      );
      // A newer reveal wins even when its scroll event has not arrived.
      const samePlace =
        now.scrollTop === before.scrollTop || now.scrollTop === clampedTop;
      if (!samePlace) kept = null;
      const shrunk =
        samePlace &&
        now.height < before.height &&
        now.dockHeight > before.dockHeight;
      // Once kept, the question stays kept as the card settles: a row that
      // shows above it for a moment, and goes, would carry it out of sight.
      const keeping =
        kept !== null &&
        now.scrollTop === kept.top &&
        bodyIntent.current === kept.intent;
      if (heading !== null && ((shrunk && before.questionVisible) || keeping)) {
        const body = cardBody.getBoundingClientRect();
        const question = heading.getBoundingClientRect();
        // Keep the question, not the end of its long thread, under the eye.
        // A thread shorter than the question shows its top, never past it.
        if (question.bottom > body.bottom)
          scrollInCard(cardBody, () => {
            cardBody.scrollTop += Math.min(
              question.bottom - body.bottom,
              Math.max(0, question.top - body.top),
            );
          });
        else if (question.top < body.top)
          scrollInCard(cardBody, () => {
            cardBody.scrollTop += question.top - body.top;
          });
        if (cardBody.scrollTop !== now.scrollTop)
          kept = { top: cardBody.scrollTop, intent: bodyIntent.current };
      } else if (shrunk && heading === null && before.atEnd) {
        scrollInCard(cardBody, () => {
          cardBody.scrollTop = cardBody.scrollHeight - cardBody.clientHeight;
        });
      }
      before = measure();
    });
    cardBody.addEventListener("scroll", onScroll);
    observer.observe(cardBody);
    observer.observe(dock);
    return () => {
      observer.disconnect();
      cardBody.removeEventListener("scroll", onScroll);
    };
  }, [panel, cardBody, replyQuestionId]);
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
  // else the card itself, never whichever control comes first, and never the
  // pinned box, which starts folded (DL-605 item 3). Once per card shown: a
  // re-read of the same card leaves focus where the reader put it.
  const focusedFor = useRef<string | null>(null);
  // The card focus was put on while its thread was on the way: once the
  // thread lands, focus goes on to the question only if the reader left it
  // on the card.
  const heldOnCard = useRef<string | null>(null);
  // The board list is light: a card opened from it shows its thread once the
  // card's own read lands, and a named question is in that thread.
  const threadHeld = card?.thread_held !== false;
  // Removed by the computer, no read of the thread is coming: a thread this
  // phone never saved stays unsaved, so waiting for it would never end.
  const removed = useSyncExternalStore(onLinkRemoved, linkRemoved);
  // biome-ignore lint/correctness/useExhaustiveDependencies: lands once per card; `focusQuestionId` is read as it was then.
  useEffect(() => {
    if (panel === null || cardId === null) {
      focusedFor.current = null;
      heldOnCard.current = null;
      return;
    }
    if (focusedFor.current === cardId) return;
    if (focusQuestionId !== null && (!threadHeld || !threadLoaded)) {
      // On the card meanwhile; on the question once its thread is here.
      if (heldOnCard.current !== cardId) panel.focus({ preventScroll: true });
      heldOnCard.current = cardId;
      return;
    }
    focusedFor.current = cardId;
    // Keys or a press moved focus while the thread loaded: it stays there.
    const now = panel.ownerDocument.activeElement;
    if (
      bodyIntent.current !== 0 ||
      (heldOnCard.current === cardId &&
        now !== panel &&
        now !== null &&
        now !== panel.ownerDocument.body)
    ) {
      return;
    }
    if (
      focusQuestionId !== null &&
      focusLinkedQuestion(focusQuestionId, dockBox.current)
    ) {
      return;
    }
    panel.focus({ preventScroll: true });
  }, [panel, cardId, threadHeld, threadLoaded]);

  if (card === null) return null;
  const title = isBoardCard(card) ? card.title : card.step_key;
  // Folded, the bar is ONE line (DL-607 item 1: it never wraps before it is
  // pressed). On a narrow bar the title takes whatever the controls leave,
  // cut short, and a press shows it whole; on a wide one it keeps at least
  // 12rem, so the view's controls take the line under it before they squeeze
  // the title to a word. Pressed, it is as wide as its words, at least 12rem
  // or the row beside back, so a long title takes the row and the controls
  // the line under it.
  const shownKind =
    shownCard !== null && isBoardCard(shownCard)
      ? kinds.find((k) => k.name === shownCard.kind)
      : undefined;
  const kindWords =
    shownKind === undefined ? null : (shownKind.label ?? shownKind.name);
  const cardTitle = (
    <h2
      id={titleId}
      data-slot="card-title"
      // The open card's title is a panel title; folded to the one line kept
      // while a reply is typed, it is body text, so that line stays one line
      // (the one place a card's title leaves its role).
      className={`text-foreground ${
        head.hidden
          ? "min-w-0 flex-[1_1_0] truncate text-body @min-[40rem]/cardbar:flex-[1_1_min(12rem,calc(100%-3.5rem))]"
          : "max-w-[calc(100%-3.5rem)] min-w-[min(12rem,calc(100%-3.5rem))] flex-[1_1_auto] text-panel break-words"
      }`}
    >
      {/* A button's words never start a native selection in WebKit, whatever
        its user-select, so the title is a focusable element with a button's
        role and keys: its text drags to select like the rest of the card. */}
      {/* biome-ignore lint/a11y/useSemanticElements: a <button> blocks native text selection in WebKit. */}
      <span
        role="button"
        tabIndex={0}
        data-testid="kanban-card-head-toggle"
        data-card-head-toggle=""
        aria-expanded={!head.hidden}
        aria-controls={`${detailsId} ${detailsId}-routing`}
        onMouseDown={(e) => {
          if (e.button !== 0) return;
          const active = e.currentTarget.ownerDocument.activeElement;
          titleTypingField.current =
            active instanceof HTMLElement && active.matches(FIELD)
              ? active
              : null;
          // The press moves focus off the box, which opens a header folded
          // for typing before the click lands; the click acts on what was seen.
          titlePressHidden.current = head.hidden;
        }}
        // A button's keys: Enter on press, Space on release, each a click.
        onKeyDown={(e) => {
          if (e.target !== e.currentTarget || e.nativeEvent.isComposing) return;
          if (e.key === " ") e.preventDefault();
          else if (e.key === "Enter") {
            e.preventDefault();
            if (!e.repeat) e.currentTarget.click();
          }
        }}
        onKeyUp={(e) => {
          if (e.target !== e.currentTarget || e.key !== " ") return;
          e.preventDefault();
          e.currentTarget.click();
        }}
        onClick={(e) => {
          const field = titleTypingField.current;
          titleTypingField.current = null;
          const wasHidden = titlePressHidden.current ?? head.hidden;
          titlePressHidden.current = null;
          if (e.detail > 0) {
            const selection = e.currentTarget.ownerDocument.getSelection();
            if (
              selection !== null &&
              !selection.isCollapsed &&
              selection.anchorNode !== null &&
              e.currentTarget.contains(selection.anchorNode)
            )
              return;
            // Only a plain press returns to typing; a selection stays selected.
            if (field?.isConnected) field.focus({ preventScroll: true });
          }
          if (wasHidden) head.show();
          else head.hide();
        }}
        className={`block min-h-11 w-full cursor-pointer select-text rounded-md py-2 text-left outline-none focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-ring ${
          head.hidden ? "truncate" : "break-words"
        }`}
      >
        {title}
      </span>
    </h2>
  );
  const cardWords = { title, body: isBoardCard(card) ? card.body : null };
  const replyName =
    replyTo === null
      ? null
      : questionName(
          replyTo,
          card.questions.indexOf(replyTo),
          cardWords,
          titleId,
        );
  // A card file is read by id, over this card's client: the phone has no path
  // to a desktop file, and both devices then read it the same way. On the
  // phone it carries the card, whose files its view turns through, with
  // Apple's markup a button there (DL-662, DL-664).
  const linkedOf = (path: string, a: KanbanAttachment): LinkedFile => {
    const read = () => client.attachmentRead(a.attachment_id, a.size);
    if (!isPhoneBuild()) return { mediaType: a.media_type, read };
    const turned = turning.current;
    turning.current = null;
    turned?.over();
    const files = turned?.files ?? filesAsListed(panel, everyFile(card));
    // The turn made from this file, so leaving it ends only that one.
    let mine: Turn | null = null;
    const linked: LinkedFile = {
      mediaType: a.media_type,
      read,
      attachment: a,
      cardId: card.id,
      card: {
        attachment: a,
        files,
        turned: turned !== null,
        focus: turned?.focus,
        // One open at a time: a turn made while another is under way takes
        // its place, and that one is over.
        open: (next, from, focus) =>
          new Promise<void>((over) => {
            const before = turning.current;
            const opening = { attachment: next, opener: from };
            mine = { files, focus, over, opening };
            turning.current = mine;
            before?.over();
            setOpening(opening);
          }),
        stop: () => {
          const left = mine;
          if (left === null || turning.current !== left) return;
          setOpening((now) => (now === left.opening ? null : now));
          endTurn();
        },
        markUp: canMarkUp(a.media_type)
          ? () => void useMarkupStore.getState().begin(client, card.id, a)
          : undefined,
        status: () => <MarkupStatus cardId={card.id} />,
      },
    };
    cardLinks.current.set(path, linked);
    return linked;
  };
  relinkRef.current = (path, a) => {
    // A relink is no turn: a turn under way stays with the file it is for.
    const turn = turning.current;
    turning.current = null;
    linkFile(path, linkedOf(path, a));
    turning.current = turn;
  };
  // Today's file, where every file opens (DL-651 item 4): never the linked
  // version. The desktop only: the phone has no way to read today's file.
  const openCurrent = (a: KanbanAttachment): (() => void) | undefined =>
    onOpenFile === undefined || isPhoneBuild()
      ? undefined
      : () => {
          client.attachmentTrust(a.attachment_id).then(
            (trust) => {
              setLinked(null);
              onOpenFile(trust.path, {
                mediaType: a.media_type,
                read: () => client.attachmentRead(a.attachment_id, a.size),
              });
            },
            (e: unknown) =>
              toast.error(
                `Couldn't open the current ${a.file_name}: ${e instanceof Error ? e.message : String(e)}`,
              ),
          );
        };
  // A marked copy landed on a new comment: said where a comment's is.
  const markupSent = (nodeId: string): void => {
    setSaved({ cardId: card.id, text: "Marked copy sent." });
    head.sent();
    keepInView(nodeId);
    onAnswered();
  };
  return (
    <CardHost
      openLink={openLink}
      previewLink={previewLink}
      linkRows={linkRows}
      files={{
        store,
        open: (attachment, opener) => setOpening({ attachment, opener }),
        answers,
        answered: () => setAnswers((n) => n + 1),
        project,
        // Off the phone a copy is marked up in Preview (DL-585 item 3); on
        // the phone, from the file's own viewer (DL-664).
        markUp: isPhoneBuild()
          ? undefined
          : (a) => void useDesktopMarkup.getState().begin(client, card.id, a),
      }}
    >
      <BoardNamesContext.Provider value={names}>
        <section
          ref={setPanel}
          tabIndex={-1}
          aria-labelledby={titleId}
          data-testid="kanban-card-detail"
          data-card-id={card.id}
          data-thread-loaded={threadLoaded}
          data-card-kind={board ? "board" : "step"}
          // Gives way to the thread and its box where the keyboard leaves too
          // little room for all of it (`phoneInputs.css`).
          data-card-panel=""
          // Everything a card says can be selected and copied
          // (`globals.css`); its controls still only press.
          data-readable=""
          data-card-head={head.hidden ? "hidden" : "shown"}
          // Only the body scrolls: with the keyboard up the card is short, and
          // a scrolling header slides the title out of reach. It takes the
          // board's whole place, with no box, border or padding round it
          // (DL-605 item 1), in the card's own colour (DL-583 item 1).
          className="relative flex min-h-0 w-full flex-1 flex-col bg-card text-body text-card-foreground outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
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
            // header is where the keyboard stays up (DL-495 item 6). The
            // title is left out: its press must keep native text selection,
            // and it hands focus back to the box itself.
            if (
              isPhoneBuild() &&
              e.target instanceof Element &&
              e.target.closest('[data-slot="card-header"]') !== null &&
              e.target.closest("[data-card-head-toggle]") === null &&
              typingIn(e.currentTarget) !== null
            )
              e.preventDefault();
          }}
        >
          <BackToBoard onBack={onClose} active={shown} />
          {/* The card's ONE bar, in the board's place (DL-583 item 2, DL-607):
            back, then the title on one line, which opens to show it whole
            with where the card is; the view's own controls, then the card's
            one "⋯" at the right (DL-610 item 1). A named container, so the
            title's room follows the bar's own width, not the window's. */}
          <div
            data-slot="card-header"
            className="@container/cardbar flex shrink-0 flex-col border-b border-l-4 px-4"
            style={colourStyle(
              columns.find((c) => c.name === (shownCard ?? card).column)
                ?.colour,
            )}
          >
            {isBoardCard(card) && (
              <CardBreadcrumb
                card={card}
                cards={boardCards.filter(isBoardCard)}
                onOpen={(id) => requestQuestion(id, "card")}
              />
            )}
            <div
              data-testid="kanban-card-bar"
              data-card-head-bar=""
              className={`flex min-h-11 flex-wrap gap-x-2 gap-y-1 ${
                head.hidden ? "items-center" : "items-start"
              }`}
            >
              <BackArrow
                data-testid="kanban-card-back"
                onBack={onClose}
                className="ml-0"
              />
              {cardTitle}
              <div className="ml-auto flex min-h-11 shrink-0 flex-wrap items-center justify-end gap-x-2 gap-y-1">
                {/* A bar too narrow for the state's words keeps its colour
                  and its name for a screen reader; the words are in the
                  details, and "Move to…" under "⋯" changes it. */}
                {shownCard !== null && isBoardCard(shownCard) && (
                  <span
                    data-card-state-short=""
                    title={columnLabel(columns, shownCard.column)}
                    className="hidden min-h-11 shrink-0 items-center @max-[22rem]/cardbar:inline-flex"
                  >
                    <span
                      aria-hidden
                      className="size-2.5 rounded-full"
                      style={{
                        backgroundColor: stateColour(
                          columns.find((c) => c.name === shownCard.column)
                            ?.colour,
                        ),
                      }}
                    />
                    <span className="sr-only">
                      State: {columnLabel(columns, shownCard.column)}
                    </span>
                  </span>
                )}
                {/* The state chip sits in the one bar (DL-607), where the
                  bar has room for its words beside the title. Use the last
                  move's card so the state stays current while the board
                  refreshes. */}
                {shownCard !== null && isBoardCard(shownCard) && (
                  <div
                    data-card-state-row=""
                    className="hidden min-h-11 min-w-0 items-center @min-[22rem]/cardbar:flex"
                  >
                    <StateChip
                      card={shownCard}
                      columns={columns}
                      busy={actionUnderway !== null}
                      onMove={
                        writesOff === null
                          ? async (column) => {
                              setActionUnderway(ACTION_LABELS.move.busy);
                              setActionFailure(null);
                              try {
                                afterMove(
                                  await client.kanbanCardMove(
                                    shownCard.id,
                                    shownCard.version,
                                    column,
                                  ),
                                );
                              } catch (error) {
                                setActionFailure({
                                  what: "move",
                                  message:
                                    error instanceof Error
                                      ? error.message
                                      : String(error),
                                });
                              } finally {
                                setActionUnderway(null);
                              }
                            }
                          : undefined
                      }
                    />
                  </div>
                )}
                {barEnd !== undefined && barEnd !== null && (
                  <div className="flex min-h-11 shrink-0 items-center gap-1">
                    {barEnd}
                  </div>
                )}
                {/* On a board card only: a run's card is its run's projection
                and changes nothing here. */}
                {shownCard !== null && isBoardCard(shownCard) && (
                  <div
                    data-testid="kanban-card-actions"
                    data-card-actions=""
                    className="flex min-h-11 shrink-0 items-center justify-end gap-2"
                  >
                    <fieldset
                      disabled={writesOff !== null}
                      aria-describedby={
                        writesOff === null ? undefined : writesOffId
                      }
                      className="contents"
                    >
                      <CardActions
                        key={shownCard.id}
                        card={shownCard}
                        columns={columns}
                        client={client}
                        boardCards={boardCards}
                        onMoved={afterMove}
                        onArchived={onArchived}
                        onDeleted={onDeleted}
                        onTakingOff={setTakingOff}
                        onFailed={setActionFailure}
                        onWorking={setActionUnderway}
                      />
                    </fieldset>
                  </div>
                )}
              </div>
            </div>
            <div
              id={detailsId}
              data-card-head-extra=""
              hidden={head.hidden}
              className="pb-2"
            >
              <p
                data-slot="card-description"
                className="text-muted-foreground [overflow-wrap:anywhere]"
              >
                {shownCard !== null && isBoardCard(shownCard) ? (
                  <>
                    In {columnLabel(columns, shownCard.column)}
                    {kindWords !== null && <> · {kindWords}</>}
                    {shownCard.branch !== null && (
                      <> · branch {shownCard.branch}</>
                    )}
                    <Family
                      card={shownCard}
                      boardCards={boardCards}
                      columns={columns}
                    />
                  </>
                ) : isBoardCard(card) ? null : (
                  <>
                    Run {card.run_id} · {columnLabel(columns, card.column)}
                  </>
                )}
              </p>
            </div>
            <div
              id={`${detailsId}-routing`}
              data-card-head-routing=""
              hidden={head.hidden}
              className="flex flex-wrap gap-2 pb-2"
            >
              {/* Only who made a card changes its words (the desktop checks
                  it too); a reader no board names cannot be told apart. */}
              {isBoardCard(card) &&
                !removed &&
                person !== null &&
                currentName(card.author, { aliases }) ===
                  currentName(person, { aliases }) && (
                  <CardEditText
                    key={card.id}
                    card={card}
                    client={client}
                    phone={isPhoneBuild()}
                    onChanged={afterMove}
                  />
                )}
              {isBoardCard(card) && !removed && (
                <CardRecipients
                  key={`${card.id}\n${card.version}`}
                  card={card}
                  choices={choices}
                  aliases={aliases}
                  client={client}
                  phone={isPhoneBuild()}
                  triggerRef={recipientsTrigger}
                  onChanged={(outcome, words) => {
                    recipientsFocus.current = {
                      cardId: card.id,
                      version: outcome.version,
                    };
                    afterMove(outcome, words);
                  }}
                />
              )}
            </div>
            {/* Seen whether or not the header is open: what the reader just
              did, or why it was refused. Always mounted: a live region
              inserted with its text is not announced. */}
            <p
              ref={statusRef}
              role="status"
              tabIndex={-1}
              data-testid="kanban-answer-status"
              // It can name an agent, whose id is often one long word. Focus
              // lands here, so its ring is drawn inside room the line keeps at
              // its sides and above and below: on the box's edge it hugged
              // the words and crossed the rule into the heading under it.
              className={`-mx-2 rounded-sm px-2 text-body wrap-break-word text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring ${
                (actionUnderway ?? savedText) === null ? "" : "mb-2 py-1.5"
              }`}
            >
              {actionUnderway ?? savedText}
            </p>
            {/* A refusal says the card is still here; once it has left the
                board, the notice below says what holds instead. */}
            {actionFailure !== null && !left && (
              <div className="pb-2">
                <ActionRefused
                  failure={actionFailure}
                  onDismiss={() => setActionFailure(null)}
                />
              </div>
            )}
          </div>
          <div
            ref={setCardBody}
            onScroll={arriving.onScroll}
            data-testid="kanban-card-body"
            // No bottom padding: the spacer at the end gives the room, and
            // keeps it when the thread scrolls to its end.
            // Positioned, so what is placed out of sight inside it (a switch's
            // hidden legend) is held by its scroll: placed against the card, a
            // legend far down a long question made the board page scroll too,
            // and the keyboard's reveal could scroll the card off the strip.
            // Takes the room the box leaves, and asks for `THREAD_MIN_PX` of
            // it: where a short window has less than the header, that and the
            // box need, the thread and the box's own area give way together,
            // each scrolling. While a reply is typed on a phone the box wins
            // the rest (`phoneInputs.css`), down to the thread's floor: four
            // lines, or a quarter of the card where that is less, so a tall
            // box scrolls inside rather than leave the thread a sliver.
            // Details, first, touch the header with no room between (DL-610
            // item 2); anything else that comes first keeps a little.
            // The floor gives way too while a refusal in the box needs the
            // room to show with who it was for, the kept text and Send
            // (`fitPinned`), until it is dismissed or sent, and while the box
            // whose "To" row is folded into its label line is written in or
            // its list is open (DL-641): who it goes to, the line being typed
            // and Send then all need the room.
            className="relative flex min-h-[min(6rem,25%)] flex-[1_1_6rem] flex-col gap-4 overflow-y-auto px-4 [&>:first-child:not([data-testid=kanban-card-details])]:mt-3 [[data-card-panel]:has([data-composer-squeezed])_&]:min-h-0 [[data-card-panel]:has([data-composer-squeezed])_&]:basis-0 [[data-card-panel]:has([data-composer-line][data-composer-writing])_&]:min-h-0 [[data-card-panel]:has([data-composer-line][data-composer-writing])_&]:basis-0 [[data-card-panel]:has([data-composer-line]_[aria-haspopup=menu][aria-expanded=true])_&]:min-h-0 [[data-card-panel]:has([data-composer-line]_[aria-haspopup=menu][aria-expanded=true])_&]:basis-0"
          >
            {isBoardCard(card) && card.body.trim() !== "" && (
              <CardDetails
                key={`${card.id}\ndetails`}
                startsFolded={startsFolded(openOn, "details")}
                text={card.body}
                links={card.links}
              />
            )}
            {shownCard !== null && isBoardCard(shownCard) && (
              <SubCardTree
                card={shownCard}
                boardCards={boardCards}
                columns={columns}
                kinds={kinds}
                onMove={
                  writesOff === null
                    ? async (child, column) => {
                        const outcome = await client.kanbanCardMove(
                          child.id,
                          child.version,
                          column,
                        );
                        onMoved();
                        return outcome.column === column;
                      }
                    : undefined
                }
              />
            )}
            {/* In the part that scrolls, so it never takes the thread's or the
              reply box's room: the card shown is the last one read. */}
            <LoadError
              testId="kanban-card-load-error"
              title={BOARD_DOWN}
              error={loadFailed}
            />
            <LoadError
              testId="kanban-card-feed-error"
              title={FEED_DOWN}
              error={feedFailed}
            />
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
                      An archived card can still save a reply.
                      <br />A deleted card cannot. Your text stays here.
                    </>
                  )}
                </AlertDescription>
              </Alert>
            )}
            {/* While a file from this card opens for markup, or why it did not. */}
            <MarkupStatus cardId={card.id} />
            <DesktopMarkupStatus cardId={card.id} />
            {/* A copy from this card whose sheet was closed unsent. */}
            {isPhoneBuild() && <UnsentMarkup cardId={card.id} />}
            {/* Who made the card, with its details on request as every entry
              in its thread has them, then whom it was sent to as it was
              made. */}
            <div className="flex flex-col gap-1">
              <div
                data-card-made-by=""
                className="flex min-h-(--touch-target) min-w-0 flex-wrap items-center gap-x-1"
              >
                <p
                  data-card-author=""
                  className="min-w-0 text-small text-muted-foreground wrap-anywhere"
                >
                  Made by {card.author}
                </p>
                <WrittenTime at={isBoardCard(card) ? card.sent_at : null} />
                <EntryDetails
                  item={card}
                  what={detailsWhat({ ...card, kind: "card" })}
                />
              </div>
              {isBoardCard(card) && <DeliveryLine item={card} />}
            </div>
            {/* The files the card was made with, or that an agent put on the
              card itself. A file the person adds goes with a comment, below,
              so it shows with the words it came with (DL-532 item 3). */}
            {cardFiles.length > 0 && (
              <Section
                key={`${card.id}\nfiles`}
                title={`Linked files (${cardFiles.length})`}
                what="linked files"
                startsFolded={startsFolded(openOn, "files")}
              >
                <p className="text-muted-foreground">{LINK_NOTE}</p>
                <AttachmentList attachments={cardFiles} />
              </Section>
            )}
            {/* Each question once, with its replies under it, ahead of the
              comments (DL-559 item 3). A question is not a comment, so
              "Comments (n)" counts the comments alone, and with none the
              heading is not drawn. */}
            {/* The board list carries no thread texts (the phone holds the
              light list only); the thread is read when the card opens, and
              until it arrives nothing blank stands in for it. */}
            {card.thread_held === false && removed ? (
              <p
                role="status"
                data-testid="kanban-thread-unsaved"
                className="text-muted-foreground"
              >
                This card's thread wasn't saved on this device.
              </p>
            ) : card.thread_held === false ? (
              <p
                role="status"
                data-testid="kanban-thread-loading"
                className="text-muted-foreground"
              >
                Loading this card's thread…
              </p>
            ) : (
              <>
                {card.questions.length > 0 && (
                  <ul
                    data-testid="kanban-questions"
                    aria-label={
                      card.questions.length === 1 ? "Question" : "Questions"
                    }
                    className="flex flex-col gap-3"
                  >
                    {card.questions.map((q, i) => (
                      <QuestionItem
                        key={q.id}
                        cardId={card.id}
                        bodyIntent={bodyIntent}
                        cardWords={cardWords}
                        cardTitleId={titleId}
                        question={q}
                        index={i}
                        questions={card.questions}
                        linked={
                          q.id === focusQuestionId ||
                          q.answers.some((a) => a.id === focusQuestionId)
                        }
                        sent={sent[q.id] ?? null}
                        replying={q.id === replyTo?.id}
                        onReply={() => pick(q.id)}
                        respond={respond}
                      />
                    ))}
                  </ul>
                )}
                {card.comments.length > 0 && (
                  <Section
                    key={`${card.id}\ncomments`}
                    title={`Comments (${card.comments.length})`}
                    what="comments"
                    startsFolded={startsFolded(openOn, "comment")}
                  >
                    <ul
                      data-testid="kanban-thread"
                      className="flex flex-col gap-3"
                    >
                      {card.comments.map((e) => (
                        <Entry
                          key={e.id}
                          entry={e}
                          kind="comment"
                          under={SECTION_LEVEL}
                          fresh={arriving.fresh.has(e.id)}
                          linked={e.id === focusQuestionId}
                          startsFolded={
                            e.id !== focusQuestionId &&
                            (openOn?.folds.has(e.id) ?? false)
                          }
                          respond={respond(e)}
                        />
                      ))}
                    </ul>
                  </Section>
                )}
                {/* No box shows this text: its question is gone, or closed with
              other words while the box is on another. */}
                {orphaned.length > 0 && (
                  <Section
                    key={`${card.id}\nkept`}
                    title="Text kept from this card"
                    what="kept text"
                    // The reader's own unsent words: never tucked out of sight,
                    // as an open question is not.
                    startsFolded={false}
                  >
                    <KeptList
                      kept={orphaned}
                      onDiscard={(questionId) => {
                        clearFieldDraft(answerDraftKey(card.id, questionId));
                        keepRecipients(answerToKey(card.id, questionId), null);
                        setDiscarded((was) => [...was, questionId]);
                      }}
                    />
                  </Section>
                )}
                <Entries
                  key={`${card.id}\noutcome`}
                  startsFolded={startsFolded(openOn, "outcome")}
                  title="Outcome"
                  kind="outcome"
                  entries={card.outcomes}
                  empty={board ? null : "No outcome yet."}
                />
                <HistoryFold
                  key={`${card.id}\nhistory`}
                  history={card.history ?? NO_ENTRIES}
                />
              </>
            )}
            {arriving.waiting !== null && (
              // Held at the foot of what shows while the reader is higher up,
              // so the comment below is one press away. A band the thread's
              // full width, ruled off above, that the thread scrolls under as
              // under the card's edge: a button floating on its own left a
              // comment's first line showing round it, cut through. Inside the
              // thread, so it never takes room a short card does not have.
              <div
                data-new-comment-band=""
                className="sticky bottom-0 z-10 -mx-4 flex shrink-0 justify-center border-t bg-card px-4 py-1"
              >
                <Button
                  variant="default"
                  size={isPhoneBuild() ? "touch" : "sm"}
                  onClick={arriving.goToWaiting}
                >
                  New comment
                  <span aria-hidden="true"> ↓</span>
                </Button>
              </div>
            )}
            <div aria-hidden className="h-2 shrink-0" />
          </div>
          {/* Pinned under the thread, never over it: the thread scrolls above
            it and what is typed stays in view (DL-546 item 2). As tall as
            what it holds, until the thread is down to its least; past that
            it scrolls. */}
          {/* Switched off whole while no change can be made. Outside the
            pinned area, so the area stays the box's own parent's parent, which
            is what it measures its room by. */}
          <fieldset
            disabled={writesOff !== null}
            aria-describedby={writesOff === null ? undefined : writesOffId}
            className="contents"
          >
            <div
              data-card-dock=""
              className="min-h-0 overflow-y-auto border-t px-4 pt-1 pb-3"
            >
              {/* Said where the reply box is, and named as the switched-off
                box's description. What was typed stays in the box, kept on
                this device, for when the link is back. */}
              {writesOff !== null && (
                <WritesOffNote
                  id={writesOffId}
                  text={writesOff}
                  data-testid="kanban-card-writes-off"
                  className="py-1"
                />
              )}
              {card.thread_stale === true && (
                <p
                  role="status"
                  data-testid="kanban-thread-stale"
                  className="py-1 text-body text-muted-foreground"
                >
                  Updating this card's thread. Your text is kept. Sending waits
                  for the latest thread.
                </p>
              )}
              {replyTo !== null ? (
                <AnswerForm
                  key={replyTo.id}
                  cardId={card.id}
                  cardTitle={title}
                  question={replyTo}
                  threadHeld={threadHeld}
                  threadStale={card.thread_stale === true}
                  headingId={replyName?.id ?? titleId}
                  client={client}
                  onSending={() => bodyIntent.current}
                  onAnswered={(outcome, text, to, intent, said) =>
                    answered(
                      card.id,
                      replyTo.id,
                      outcome,
                      text,
                      to,
                      intent,
                      said,
                    )
                  }
                  onStale={onStale}
                  reads={reads}
                  misses={misses}
                  boardError={boardError}
                  boxRef={dockBox}
                  dock={dock(() => pick(null))}
                  defaultTo={
                    replyRecipients(replyTo.author, names, person, card) ??
                    NO_NAMES
                  }
                  keptTo={(k) => keptOnCard(k, names, card) ?? k.names}
                  seen={lastRecipientsChange(card)}
                  choices={choices}
                />
              ) : (
                <CommentForm
                  key={card.id}
                  cardId={card.id}
                  cardTitle={title}
                  threadReady={threadHeld && card.thread_stale !== true}
                  reads={reads}
                  misses={misses}
                  client={client}
                  boxRef={dockBox}
                  dock={dock()}
                  to={commentRecipients}
                  setTo={(names) => setCommentTo(card, names)}
                  choices={choices}
                  onSending={() => {
                    setSaved(null);
                    return bodyIntent.current;
                  }}
                  onSaved={(nodeId, sentTo, intent, keepEditor) => {
                    // A late confirmation must not change the newer editor's recipients.
                    if (!keepEditor)
                      setCommentTo(card, nextAfterSend(startTo, sentTo));
                    setSaved({ cardId: card.id, text: "Comment saved." });
                    // Said in the header, which a short window folded for the
                    // writing.
                    head.sent();
                    if (
                      intent === bodyIntent.current &&
                      (!keepEditor || bodyIntent.current === 0)
                    )
                      keepInView(nodeId);
                    onAnswered();
                  }}
                />
              )}
            </div>
          </fieldset>
          <CardFileOpen
            opening={opening}
            onOpenFile={
              onOpenFile && ((path, a) => onOpenFile(path, linkedOf(path, a)))
            }
            onDone={() => {
              setOpening(null);
              // A turn the person declined, or that failed, is over.
              endTurn();
            }}
          />
          {linked !== null &&
            (linked.view === "preview" ? (
              <LinkPreview
                key={linked.opening.attachment.attachment_id}
                client={client}
                opening={linked.opening}
                onClose={() => setLinked(null)}
                onFull={() =>
                  setLinked({ opening: linked.opening, view: "full" })
                }
                onOpenCurrent={openCurrent(linked.opening.attachment)}
              />
            ) : (
              <LinkFullView
                key={linked.opening.attachment.attachment_id}
                client={client}
                opening={linked.opening}
                onClose={() => setLinked(null)}
                onOpenCurrent={openCurrent(linked.opening.attachment)}
              />
            ))}
          <PhoneMarkupSheet
            client={client}
            cardId={card.id}
            cardTitle={title}
            choices={choices}
            defaultTo={commentRecipients}
            onSent={markupSent}
          />
          <DesktopMarkupSheet
            client={client}
            cardId={card.id}
            cardTitle={title}
            choices={choices}
            defaultTo={commentRecipients}
            onSent={markupSent}
          />
          <CardGone
            card={card}
            open={left && keptId !== card.id}
            onKeep={() => setKeptId(card.id)}
            onClose={onClose}
          />
        </section>
      </BoardNamesContext.Provider>
    </CardHost>
  );
}
