/**
 * Kanban board UI, mounted in the app or by the standalone `main.tsx`. The board is a
 * projection of the work graph ({@link useKanbanBoard}) with columns
 * taken from the declaration; run lifecycle status comes from the
 * durable event log ({@link useWorkflowEvents}), since the run node carries none.
 *
 * WHY a run selector THEN a per-run board: `step_key` is unique only WITHIN a
 * run, so the strip shows ONE run's cards and never bleeds another run's in.
 *
 * ERROR SURFACE: a rejected poll on either feed renders as a
 * `[role="alert"][data-tone="error"]` banner — never console-only. The pollers
 * keep retrying, so the banner clears itself on the next successful poll.
 * With a card shown, the card says it in its own scrolling part instead.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { BackArrow } from "@/components/ui/back-arrow";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
import { BoardFlowPane } from "@/features/flow/BoardFlowPane";
import {
  BOARD_FLOW_WORDS,
  type FlowShape,
  useBoardFlow,
} from "@/features/flow/useBoardFlow";
import { useBoardHome } from "@/lib/boardHome";
import {
  type BoardSearchMode,
  createHyllaClient,
  type HyllaClient,
  type KanbanBoard,
  type KanbanColumn,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { MEANING_SETTING_PLACE } from "@/lib/hylla/boardSearchWords";
import {
  forgetLinkedReturn,
  type LinkedWhat,
  leaveLinkedQuestion,
  settleQuestion,
  useLinkedQuestion,
} from "@/lib/questionLink";
import {
  linkRemoved,
  linkStatus,
  onLinkRemoved,
  onLinkStatus,
} from "@/lib/remote/linkStatus";
import { VIEW_NAME } from "@/lib/viewNames";
import {
  type LinkedFile,
  settleAskedCard,
  useAskedCard,
} from "@/modules/editor/lib/linkedFiles";
import {
  dropAnsweredQuestions,
  dropOpenedQuestions,
} from "@/modules/notices/bell";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  Add01Icon,
  LayoutTwoColumnIcon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactElement,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { ArchivedLane } from "./ArchivedLane";
import { BoardColumns } from "./BoardColumns";
import { BoardFinder } from "./BoardFinder";
import { BoardLayoutChoice } from "./BoardLayoutChoice";
import { BoardTransferStatus } from "./BoardTransferStatus";
import {
  columnLabel,
  isBoardCard,
  newestRunFirst,
  onBoardFace,
  type RunStatus,
  type RunSummary,
} from "./board";
import { BoardContexts, type BoardSessions } from "./boardNames";
import {
  type BoardFilter,
  cardAuthors,
  columnsShown,
  compareCards,
  isFiltered,
  NO_FILTER,
  type ShownSort,
  SORT_LABEL,
  shownCardIds,
  viewBoard,
} from "./boardView";
import { namesInWords } from "./Composer";
import { type Landing, orderPosition } from "./cardDrag";
import { KanbanBoardView } from "./KanbanBoardView";
import {
  type DetailCard,
  KanbanCardDetail,
  refusalReason,
} from "./KanbanCardDetail";
import { keepScroll, scrolledFromTop, scrollToTop } from "./keepScroll";
import { BOARD_DOWN, FEED_DOWN, LoadError } from "./LoadError";
import { UnsentMarkup } from "./markup/PhoneMarkupViews";
import { NewCardPanel } from "./NewCard";
import { withNotHeld } from "./notHeld";
import { openThreadNotice, useOpenCard } from "./openCard";
import { sentTo } from "./recipients";
import {
  countCommentsOnce,
  forgetClosed,
  markSeen,
  openOn,
  useSeenQuestions,
} from "./seen";
import { useBoardFlowDirection } from "./useBoardFlowDirection";
import { useBoardLayout } from "./useBoardLayout";
import { useBoardSearch } from "./useBoardSearch";
import { useBoardSort } from "./useBoardSort";
import type { MoveOutcome } from "./useCardMover";
import { useFitsSticky } from "./useFitsSticky";
import { useKanbanBoard } from "./useKanbanBoard";
import { useWorkflowEvents } from "./useWorkflowEvents";
import { WRITES_OFF, WRITES_REMOVED, WritesOffNote } from "./WritesOff";

const NO_COLUMNS: readonly KanbanColumn[] = [];

/** Columns that say the same words: the same names and labels, in order. */
function sameColumnLabels(
  a: readonly KanbanColumn[],
  b: readonly KanbanColumn[],
): boolean {
  return (
    a === b ||
    (a.length === b.length &&
      a.every((c, i) => c.name === b[i].name && c.label === b[i].label))
  );
}

/** Short, stable run-id suffix (last 6 chars) — disambiguates duplicate
 * workflow names in the run selector without dumping the full ULID. */
function shortRunId(runId: string): string {
  return runId.length > 6 ? `#${runId.slice(-6)}` : `#${runId}`;
}

/** `HH:MM:SS` local start time from an epoch-ms marker (screen-reader-friendly
 * disambiguator for byte-identical workflow-named runs). Guards a non-finite ts
 * (0/NaN) by omitting the time rather than rendering "Invalid Date". */
function startedAtLabel(startedTsMs: number): string {
  return Number.isFinite(startedTsMs) && startedTsMs > 0
    ? new Date(startedTsMs).toLocaleTimeString()
    : "";
}

/** Badge variant per run status; `failed` also carries `data-tone="error"` so
 * the error surface is assertable without coupling to the visual variant. */
function statusVariant(
  status: RunStatus,
): "default" | "secondary" | "destructive" | "outline" {
  switch (status) {
    case "failed":
      return "destructive";
    case "completed":
      return "secondary";
    case "cancelled":
      return "outline";
    case "unknown":
      return "outline";
    case "running":
      return "default";
  }
}

/** A run's lifecycle status pill. `data-run-status` = the stable token e2e drives
 * selection by; `data-tone="error"` is set ONLY for `failed` (fail-loud surface). */
function StatusBadge({ status }: { status: RunStatus }): ReactElement {
  return (
    <Badge
      variant={statusVariant(status)}
      data-run-status={status}
      data-tone={status === "failed" ? "error" : undefined}
    >
      {status}
    </Badge>
  );
}

/** A card's own button in the board's columns, by the card's id. */
function cardOnBoard(root: HTMLElement, cardId: string): HTMLElement | null {
  for (const el of root.querySelectorAll<HTMLElement>(
    "[data-column] [data-board-card-id], [data-column] [data-card-id]",
  )) {
    if ((el.dataset.boardCardId ?? el.dataset.cardId) === cardId) return el;
  }
  return null;
}

/**
 * The heading of the column holding card `cardId` too far down to draw: it
 * takes focus in the card's place, so focus never falls to the page.
 */
function farHeading(root: HTMLElement, cardId: string): HTMLElement | null {
  for (const section of root.querySelectorAll<HTMLElement>(
    "section[data-column][data-far-cards]",
  )) {
    if (section.dataset.farCards?.split(" ").includes(cardId))
      return section.querySelector<HTMLElement>("[data-column-heading]");
  }
  return null;
}

/**
 * The tile, or the far column heading, of the nearest card above sub-card
 * `cardId` on the board: a sub-card has no tile of its own. `undefined` when
 * the card is not a sub-card; `null` when no card above it is on the board.
 * A stored loop of parents ends the walk.
 */
function ancestorOnBoard(
  root: HTMLElement,
  board: KanbanBoard | null,
  cardId: string,
): HTMLElement | null | undefined {
  if (board === null) return undefined;
  const parentOf = new Map(
    [...board.free_cards, ...(board.archived_cards ?? [])].map((c) => [
      c.id,
      c.parent,
    ]),
  );
  let at = parentOf.get(cardId);
  if (at === undefined) return undefined;
  const walked = new Set([cardId]);
  for (; at !== undefined && !walked.has(at); at = parentOf.get(at)) {
    walked.add(at);
    const el = cardOnBoard(root, at) ?? farHeading(root, at);
    if (el !== null) return el;
  }
  return null;
}

const WRITES_OFF_ID = "kanban-writes-off";

/**
 * The room a line above a shown card keeps. A card takes the page edge to
 * edge, so a line over it gets the board's own side padding back, and a little
 * above and below, rather than sitting on the screen's edge.
 */
const CARD_LINE_ROOM = "px-4 py-1.5 @min-[48rem]:px-6";

/**
 * A header button where the board's own controls have under 18rem, as in a
 * panel under 20rem (the narrowest sidebar) or beside the app's own buttons:
 * its icon alone in a 28 px square, so the board's name keeps its whole width
 * on the header's one line. A phone keeps its 44 pt finger targets.
 *
 * The header's width steps measure the board's own controls, not the panel:
 * a panel 20rem wide leaves them 18rem after the header's side room, 24rem
 * leaves 22rem and 30rem leaves 28rem.
 */
const NARROW_ICON_BUTTON = isPhoneBuild()
  ? ""
  : "@max-[18rem]:size-7 @max-[18rem]:px-0";

/** When a saved board last matched the computer, in the reader's own words. */
function savedLabel(savedAt: string | null): string {
  if (savedAt === null) return "earlier";
  const at = new Date(savedAt);
  return Number.isNaN(at.getTime())
    ? "earlier"
    : at.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** A selector entry: `status` is `null` when the event log holds no row for the
 * run — unknown is shown as unknown, never guessed. */
type SelectorRun = Omit<RunSummary, "status"> & { status: RunStatus | null };

/**
 * The selector's runs: every work-graph run, with status and recency from the
 * event log where the log has the run. A work-graph run the log lacks still
 * lists — the board is the source of what exists — ranked after the logged ones.
 */
function selectorRuns(
  boardRuns: { run_id: string; workflow: string }[],
  logged: RunSummary[],
): SelectorRun[] {
  const byId = new Map(logged.map((r) => [r.runId, r]));
  const merged: SelectorRun[] = boardRuns.map(
    (r) =>
      byId.get(r.run_id) ?? {
        runId: r.run_id,
        workflow: r.workflow === "" ? null : r.workflow,
        status: null,
        lastTsMs: 0,
        lastSeq: -1,
        startedTsMs: 0,
      },
  );
  return merged.sort(newestRunFirst);
}

/**
 * The card `id` is, or the card it is on: a comment's push opens the card it
 * is on, as a question's does, and a link may name a card, a reply or an
 * outcome too.
 */
function cardHolding(board: KanbanBoard, id: string) {
  return [...board.cards, ...board.free_cards].find(
    (c) =>
      c.id === id ||
      c.questions.some(
        (q) => q.id === id || q.answers.some((a) => a.id === id),
      ) ||
      c.comments.some((e) => e.id === id) ||
      c.outcomes.some((e) => e.id === id),
  );
}

/**
 * The board. Auto-selects the NEWEST run once runs load; the user picks
 * another via the run selector. StrictMode-safe: the auto-select effect only
 * writes when the current selection is absent/stale (idempotent).
 *
 * @param client optional injected FE seam (tests); defaults to the auto-detected
 *   transport (HTTP devserver in a plain browser, Tauri `invoke` in the shell).
 * @param actions what the app offers for this view (expand, minimize, move),
 *   beside the heading so the view is named once.
 * @param onOpenFile opens a file where every file in the app opens;
 *   absent where the board runs alone, which then says it cannot open one
 * @param shown whether the board is on screen now. A board kept behind
 *   another tab takes no back gesture: back belongs to what is in front.
 */
export default function KanbanPage({
  client,
  actions,
  onOpenFile,
  onCardOpenChange,
  shown = true,
}: {
  client?: HyllaClient;
  actions?: ReactNode;
  onOpenFile?: (path: string, linked: LinkedFile) => void;
  shown?: boolean;
  onCardOpenChange?: (open: boolean) => void;
} = {}): ReactElement {
  // One seam for the feeds and the answer box, so all three reach one backend.
  const [seam] = useState(() => client ?? createHyllaClient());
  const { runs, error: feedError } = useWorkflowEvents(seam);
  // Without a seam of the caller's own, the board comes from the app's shared
  // reader, which the desktop's notices read through too: one poll, not two.
  const {
    board,
    error: boardError,
    reads,
    threadReads,
    threadReadSequence,
    threadFailures,
    threadWaits,
    offBoard,
    misses,
    refresh,
    retry,
    hold,
    readThread,
    stale,
    savedAt,
    keepProblem,
    retryStopped,
  } = useKanbanBoard(client);
  const loading = board === null && boardError === null;
  // The flow layout reads the whole board's graph once the board is read, and
  // again on each board read after, as the columns do.
  const [layout, chooseLayout] = useBoardLayout();
  const boardHere = board !== null;
  const readFlow = useMemo(
    () =>
      layout === "flow" && boardHere
        ? () => seam.kanbanBoardGraph(false)
        : null,
    [layout, boardHere, seam],
  );
  const [flowDirection, chooseFlowDirection] = useBoardFlowDirection();
  // Every picker on the board lists these sessions and may take one off the
  // list; the board reads again so every picker shows the list as it is,
  // after a refusal too, which may come from a list already out of date.
  const listedSessions = board?.sessions;
  const sessions = useMemo<BoardSessions>(
    () => ({
      sessions: listedSessions ?? [],
      remove: async (name: string) => {
        try {
          await seam.boardSessionRemove(name);
        } finally {
          refresh();
        }
      },
    }),
    [listedSessions, seam, refresh],
  );
  // On the phone a read fails because the link to the computer is down, and
  // the link's own band already says so: the board says nothing more.
  const linkDown = useSyncExternalStore(
    onLinkStatus,
    () => linkStatus() === "lost",
  );
  // Removed by the computer, no read lands again and none is coming. The
  // band above says why, once and in full, with Pair again: every view here
  // says only its own effect, in a few words, or nothing.
  const removed = useSyncExternalStore(onLinkRemoved, linkRemoved);
  const boardDown = removed || linkDown ? null : boardError;
  const feedDown = removed || linkDown ? null : feedError;
  // The desktop is the only truth and nothing is queued: with the link down,
  // or a board that has never matched in this run and cannot be read, every
  // change is off and says why, rather than failing on a press.
  const writesOff = removed
    ? WRITES_REMOVED
    : linkDown || (stale && boardError !== null && reads === 0)
      ? WRITES_OFF
      : null;

  // By id, so each poll's fresh card replaces the one shown.
  const [openCardId, setOpenCardId] = useState<string | null>(null);
  const threadNoticeId = removed || linkDown ? null : openCardId;
  const [openThread, setOpenThread] = useState<{
    id: string | null;
    after: number;
    loaded: boolean;
  }>({ id: null, after: 0, loaded: false });
  // Readiness belongs to this open, not to a cached thread or its comment count.
  // Once rendered complete it stays ready while this open keeps its old thread.
  let threadLoaded = false;
  if (openThread.id !== openCardId) {
    setOpenThread({
      id: openCardId,
      after: threadReadSequence,
      loaded: false,
    });
  } else if (openCardId !== null) {
    threadLoaded =
      openThread.loaded ||
      (threadReads.get(openCardId) ?? 0) > openThread.after ||
      offBoard.get(openCardId) != null;
    if (threadLoaded && !openThread.loaded)
      setOpenThread({ ...openThread, loaded: true });
  }
  // The board list is light; the open card's whole thread is read while it
  // is open, and again whenever it changes.
  useEffect(
    () => (openCardId === null ? undefined : hold(openCardId)),
    [openCardId, hold],
  );
  const opener = useRef<HTMLButtonElement | null>(null);
  // The question a tapped push named: its card opens on it.
  const [focusQuestionId, setFocusQuestionId] = useState<string | null>(null);
  // What a tap or a link asked for that the board does not show.
  const [linkMissed, setLinkMissed] = useState<{
    id: string;
    what: LinkedWhat;
  } | null>(null);
  // What the board last did at the developer's hand, said where focus lands.
  const [notice, setNotice] = useState<string | null>(null);
  const noticeRef = useRef<HTMLParagraphElement | null>(null);
  // The person is making a card, in the board's own place as a card is shown.
  const [creating, setCreating] = useState(false);
  const creatingNow = useRef(false);
  creatingNow.current = creating;
  const newCardButton = useRef<HTMLButtonElement | null>(null);
  // Where focus goes once the board is back after making a card.
  const backFromNew = useRef<"button" | "notice" | null>(null);
  // The card the panel closed on is gone, so focus cannot return to it.
  const closedOnTakeOff = useRef(false);
  const linked = useLinkedQuestion();
  // The board on screen when the tap arrived, which may predate the question.
  const boardAtTap = useRef<{ seq: number; board: KanbanBoard | null } | null>(
    null,
  );
  // What a link row names another card or its comments by.
  const allCards = useMemo<readonly DetailCard[]>(
    () =>
      board === null
        ? []
        : [
            ...board.cards,
            ...board.free_cards,
            ...(board.archived_cards ?? []),
          ],
    [board],
  );
  const { openCard, openCardGone, openCardGoneAs } = useOpenCard(
    openCardId,
    board,
    offBoard,
  );
  const shownId = openCard?.id ?? null;
  // The card the board must draw wherever it sits in its column: the one open
  // now, which the way back focuses. The board draws only the cards near view
  // otherwise, and draws a card it moves by key or drag itself.
  const [reveal, setReveal] = useState<string | null>(null);
  if (shownId !== null && shownId !== reveal) setReveal(shownId);

  // A card is shown in the board's own place. The board stays mounted
  // and hidden behind it, and its scroll is kept for the way back.
  const rootRef = useRef<HTMLDivElement | null>(null);
  const restoreScroll = useRef<
    ((anchorNow: HTMLElement | null) => void) | null
  >(null);
  // The card on screen as of the last paint; null while the board is.
  const lastShown = useRef<string | null>(null);
  // Read by the way back, which walks a sub-card's parents.
  const boardNow = useRef(board);
  boardNow.current = board;
  // The cards open before this one, newest last: back goes to the one before
  // (history back), and from the first, to the board. Emptied whenever the
  // board itself is shown.
  const trail = useRef<string[]>([]);
  const openNow = useRef<string | null>(null);
  openNow.current = openCardId;
  // The board's home was asked for: once the card is gone, the board shows
  // from its top rather than where the reader left it.
  const homeAsked = useRef(false);
  // The first card of the open run of cards came by a tapped push or a bell
  // row: once back walks past it, back goes on to the screen that tap took
  // the reader from, wherever the cards between led.
  const cameByLink = useRef(false);
  const showCard = useCallback(
    (cardId: string, from: HTMLButtonElement | null, byLink = false): void => {
      // A card opened from another card keeps the board's place from
      // before the first.
      const root = rootRef.current;
      if (lastShown.current === null && root !== null) {
        restoreScroll.current = keepScroll(root, cardOnBoard(root, cardId));
      }
      const was = openNow.current;
      if (was === null) cameByLink.current = byLink;
      if (was !== null && was !== cardId) trail.current.push(was);
      opener.current = from;
      // A card opened by a tapped push takes the place of a card being made,
      // whose text is kept on the device for when the person comes back.
      setCreating(false);
      setOpenCardId(cardId);
    },
    [],
  );
  // Back on the board: its scroll as it was, the card left from where it was
  // on screen, then focus on it without scrolling to it. Before paint, so no
  // frame shows the board anywhere else.
  useLayoutEffect(() => {
    if (shownId !== null) {
      lastShown.current = shownId;
      return;
    }
    const left = lastShown.current;
    if (left === null) return;
    lastShown.current = null;
    trail.current = [];
    // This draw holds the card the way back reaches; after it, a later move
    // of that card by anyone draws no more of where it goes.
    setReveal(null);
    const onBoard =
      rootRef.current === null ? null : cardOnBoard(rootRef.current, left);
    if (homeAsked.current) {
      homeAsked.current = false;
      restoreScroll.current = null;
      if (rootRef.current !== null) scrollToTop(rootRef.current);
      return;
    }
    restoreScroll.current?.(onBoard);
    restoreScroll.current = null;
    // The card the view closed on is gone, so focus goes where that is said.
    if (closedOnTakeOff.current) {
      closedOnTakeOff.current = false;
      noticeRef.current?.focus({ preventScroll: true });
      return;
    }
    // Opened by a link, or from a list it has since left: the card itself,
    // or its column's heading where the card is too far down to draw. A
    // sub-card has no tile of its own, so the nearest card above it on the
    // board takes focus, else the header's Columns button.
    const root = rootRef.current;
    let back: HTMLElement | null = opener.current?.isConnected
      ? opener.current
      : null;
    if (back === null && root !== null) {
      back = onBoard ?? farHeading(root, left);
      if (back === null) {
        const above = ancestorOnBoard(root, boardNow.current, left);
        if (above !== undefined) back = above ?? columnsButtonRef.current;
      }
    }
    // A card someone else took off the board has no tile left to return to.
    (back ?? columnsButtonRef.current)?.focus({ preventScroll: true });
  }, [shownId]);

  // Back on the board from making a card: focus where the reader was, or on
  // the line saying the card was made. Before paint, as the way back from a
  // card is.
  useLayoutEffect(() => {
    if (creating) return;
    if (homeAsked.current && openNow.current === null) {
      homeAsked.current = false;
      backFromNew.current = null;
      if (rootRef.current !== null) scrollToTop(rootRef.current);
      return;
    }
    const to = backFromNew.current;
    backFromNew.current = null;
    if (to === "notice") noticeRef.current?.focus({ preventScroll: true });
    else if (to === "button") newCardButton.current?.focus();
  }, [creating]);

  // What this reader has seen, so a card asking something new, holding a
  // comment someone else wrote, or that someone added him to, wears a bubble.
  // Opening a card sees all of it and takes their notices out of the bell (a
  // notice of an add names the card itself); a re-read while it is open sees
  // any it gained.
  const seen = useSeenQuestions();
  useEffect(() => {
    if (openCard === null) return;
    markSeen(openOn(openCard));
    dropOpenedQuestions([
      openCard.id,
      ...openCard.questions.map((q) => q.id),
      ...openCard.comments.map((c) => c.id),
    ]);
  }, [openCard]);
  // Before paint, so the comments and adds already on the board when this
  // device first reads it never flash a bubble.
  useLayoutEffect(() => {
    if (board !== null) countCommentsOnce(board, !stale);
  }, [board, stale]);
  // Each read: what is answered leaves the bell, and the oldest of what is no
  // longer open is forgotten, so the seen list stays bounded.
  useEffect(() => {
    if (board === null) return;
    dropAnsweredQuestions(board);
    forgetClosed(
      new Set([...board.cards, ...board.free_cards].flatMap(openOn)),
    );
  }, [board]);
  // The cards the columns can show: a sub-card shows only in its opened parent.
  const boardCards = useMemo(
    () => board?.free_cards.filter(onBoardFace).length ?? 0,
    [board],
  );
  // A shown Archived lane holding cards is the only way back to them.
  const archivedCount = board?.archived_count ?? 0;
  const archivedShown =
    board?.archived_lane_shown === true && archivedCount > 0;
  const [sort, setSort] = useBoardSort();
  const [filter, setFilter] = useState<BoardFilter>(NO_FILTER);
  const [searchMode, setSearchMode] = useState<BoardSearchMode>("keyword");
  const search = useBoardSearch(seam, filter.text, searchMode, board);
  // Said when a mode the person chose stops being offered.
  const [modeNotice, setModeNotice] = useState<string | null>(null);
  // The person chose to search by meaning, so the finder keeps a line for
  // what that has to say. Only the person's own choice adds or takes it away,
  // so nothing below moves when news comes or goes.
  const [meaningChosen, setMeaningChosen] = useState(false);
  // A mode the host stopped offering, such as meaning turned off in Settings,
  // falls back to words, and the person is told why.
  useEffect(() => {
    if (search.modes.includes(searchMode)) return;
    setSearchMode("keyword");
    setModeNotice(
      `Search by meaning is off now, so the board searches by words. Turn it on in ${MEANING_SETTING_PLACE}.`,
    );
  }, [search.modes, searchMode]);
  // Offered again, the notice no longer holds.
  useEffect(() => {
    if (search.modes.length > 1) setModeNotice(null);
  }, [search.modes]);
  // While words are in the box the best match comes first, unless the reader
  // picks another order for this search; the saved sort is left as it was.
  const searchOn = filter.text.trim() !== "";
  const [searchSort, setSearchSort] = useState<ShownSort>("best");
  useEffect(() => {
    if (!searchOn) setSearchSort("best");
  }, [searchOn]);
  const shownSort: ShownSort = searchOn ? searchSort : sort;
  const [headerBar, setHeaderBar] = useState<HTMLElement | null>(null);
  const headerSticks = useFitsSticky(headerBar);
  const chooseSort = (next: ShownSort): void => {
    if (searchOn) setSearchSort(next);
    else if (next !== "best") setSort(next);
  };

  // The person's own columns, and their moves.
  const [columnsOpen, setColumnsOpen] = useState(false);
  // Where focus goes back to when the list closes: the button that opened it,
  // or the header's Columns button when that one is gone (WCAG 2.4.3).
  const columnsOpener = useRef<HTMLElement | null>(null);
  const columnsButtonRef = useRef<HTMLButtonElement | null>(null);
  const openColumns = (from: HTMLElement) => {
    columnsOpener.current = from;
    setColumnsOpen(true);
  };
  const columnsReturn = (): HTMLElement | null => {
    const from = columnsOpener.current;
    return from?.isConnected === true ? from : columnsButtonRef.current;
  };
  // What a refused move or restore says, under a title naming which it was.
  // `untilReadPast` marks an alert that only says the board is behind: it
  // holds until a board read lands after that count, and no longer.
  const [moveError, setMoveError] = useState<{
    title: string;
    reason: string;
    untilReadPast?: number;
  } | null>(null);
  const readsNow = useRef(reads);
  readsNow.current = reads;
  useEffect(() => {
    const past = moveError?.untilReadPast;
    if (past !== undefined && reads > past) setMoveError(null);
  }, [reads, moveError]);
  const moving = useRef(false);
  // A card moved by key keeps focus, even where it changed column; landed
  // too far down to draw, its column's heading takes focus, and the notice
  // says where it went.
  const keepFocus = useRef<string | null>(null);
  useLayoutEffect(() => {
    const id = keepFocus.current;
    const root = rootRef.current;
    if (id === null || root === null || board === null) return;
    const el = cardOnBoard(root, id) ?? farHeading(root, id);
    if (el === null) return;
    if (!el.contains(document.activeElement))
      el.focus({ preventScroll: false });
    keepFocus.current = null;
  }, [board]);
  /**
   * Asks the desktop to put `card` at `landing`. Settles `moved` once it moved
   * and the board read after the move is in hand, so a next move is worked
   * out from where the card now is; `refused` when nothing moved; `unread`
   * when it moved but the board could not be read again, which is said as an
   * error, never as a move that did not happen.
   */
  const moveCard = (
    card: KanbanFreeCard,
    landing: Landing,
  ): Promise<MoveOutcome> => {
    if (board === null) return Promise.resolve("refused");
    if (moving.current) {
      setNotice("Still moving the last card. Try again in a moment.");
      return Promise.resolve("refused");
    }
    const column = board.columns.find((c) => c.name === landing.column);
    const order =
      column?.order ??
      board.free_cards
        .filter((c) => c.column === landing.column)
        .sort(compareCards("board"))
        .map((c) => c.id);
    const position = orderPosition(order, card.id, landing.before);
    // Under any other order a placed card would seem not to move, so the
    // board shows the person's own order.
    const switched = shownSort !== "board";
    if (switched) {
      if (searchOn) setSearchSort("board");
      else setSort("board");
    }
    if (document.activeElement?.closest("[data-board-card-id]"))
      keepFocus.current = card.id;
    moving.current = true;
    setMoveError(null);
    const where = columnLabel(board.columns, landing.column);
    return seam
      .kanbanCardMove(card.id, card.version, landing.column, position)
      .then(
        () => {
          // A card leaving the person's own column is sent, to whom it names.
          // A pin keeps a card at the top and nowhere else. Counted as the
          // card's thread counts it, in the column's whole order.
          const own = (name: string) =>
            board.columns.some((c) => c.name === name && c.private === true);
          const said =
            own(card.column) && !own(landing.column)
              ? `Sent “${card.title}” to ${namesInWords(sentTo(card))}. It is in ${where} now.`
              : card.pinned === true
                ? `Moved “${card.title}” to ${where}. It is pinned, so it stays at the top.`
                : `Moved “${card.title}” to place ${position + 1} in ${where}.`;
          setNotice(
            switched
              ? `${said} Showing ${SORT_LABEL.board}: a card stays where you put it until something new happens on it.`
              : said,
          );
          return true;
        },
        (e: unknown) => {
          keepFocus.current = null;
          setMoveError({
            title: "Card not moved",
            reason: refusalReason(e instanceof Error ? e.message : String(e)),
          });
          return false;
        },
      )
      .then((moved) => {
        moving.current = false;
        return refresh().then((read): MoveOutcome => {
          if (!moved) return "refused";
          if (read) return "moved";
          // The move landed; only the screen is behind. Saying it did not
          // move would send the person to move it again.
          keepFocus.current = null;
          setMoveError({
            title: "Card moved, board not refreshed",
            reason: `“${card.title}” moved, but the board could not be read again, so it may not show where the card is now.`,
            untilReadPast: readsNow.current,
          });
          return "unread";
        });
      });
  };
  // The lane restores; the board says what came of it, where moves are said.
  const archivedLane =
    board === null ? null : (
      <ArchivedLane
        client={seam}
        count={archivedCount}
        off={writesOff === null ? null : WRITES_OFF_ID}
        onRestored={(card) => {
          setMoveError(null);
          setNotice(`Restored “${card.title}”.`);
        }}
        onRefused={(_card, reason) =>
          setMoveError({ title: "Card not restored", reason })
        }
        onChanged={() => void refresh()}
      />
    );
  const hiddenColumns = board?.columns.filter((c) => c.hidden === true) ?? [];
  const allHidden =
    board !== null &&
    board.columns.length > 0 &&
    hiddenColumns.length === board.columns.length;

  // Newest-first (`newestRunFirst`): the selector lists the freshest run at the
  // top and drives the default selection.
  const sortedRuns = useMemo(
    () => (board === null ? [] : selectorRuns(board.runs, runs)),
    [board, runs],
  );

  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
  // Auto-select the newest run when nothing valid is selected (first load, or the
  // prior selection aged out of the window). Idempotent → StrictMode-safe.
  useEffect(() => {
    if (sortedRuns.length === 0) return;
    if (
      selectedRunId === null ||
      !sortedRuns.some((r) => r.runId === selectedRunId)
    ) {
      setSelectedRunId(sortedRuns[0].runId);
    }
  }, [sortedRuns, selectedRunId]);

  const selectedRun = sortedRuns.find((r) => r.runId === selectedRunId) ?? null;
  const shownRunId = selectedRun?.runId ?? null;
  const view = useMemo(
    () =>
      board === null
        ? null
        : viewBoard(board, shownRunId, shownSort, filter, search.answer),
    [board, shownRunId, shownSort, filter, search.answer],
  );
  const authors = useMemo(
    () => (board === null ? [] : cardAuthors(board, shownRunId, filter.text)),
    [board, shownRunId, filter.text],
  );
  // The flow is the board as a graph: every card and tie read, sub-cards and
  // hidden columns too. While a search or a filter narrows the board, it
  // draws only the cards the columns draw for it and the chosen run. Each
  // column is said by the words the columns use.
  // A board read brings new column objects; the label function changes only
  // when a column's name or label does, so the flow maps nothing again.
  const labelled = useRef<readonly KanbanColumn[]>(NO_COLUMNS);
  const readColumns = board?.columns ?? NO_COLUMNS;
  if (!sameColumnLabels(labelled.current, readColumns))
    labelled.current = readColumns;
  const labelledColumns = labelled.current;
  const flowColumnLabel = useCallback(
    (id: string) => columnLabel(labelledColumns, id),
    [labelledColumns],
  );
  const narrowed = isFiltered(filter);
  const flowShape = useMemo<FlowShape>(
    () => ({
      keep:
        view === null || !narrowed
          ? null
          : shownCardIds(
              columnsShown(view.board, shownRunId, filter.column, view.within),
            ),
      columnLabel: flowColumnLabel,
    }),
    [view, narrowed, shownRunId, filter.column, flowColumnLabel],
  );
  // Behind an open card or a card being made, the flow reads and lays out
  // nothing; it reads once on the way back if the board moved meanwhile.
  const flow = useBoardFlow(
    readFlow,
    BOARD_FLOW_WORDS,
    reads,
    flowShape,
    openCard !== null || creating,
  );

  // A board read before the tap may lack the question, so that one is refreshed
  // and only a read taken after the tap can say the question is gone.
  useEffect(() => {
    if (linked === null) return;
    if (boardAtTap.current?.seq !== linked.seq) {
      boardAtTap.current = { seq: linked.seq, board };
      refresh();
    }
    if (board === null) return;
    const holder = cardHolding(board, linked.id);
    if (holder === undefined) {
      if (board === boardAtTap.current.board) return;
      settleQuestion(linked);
      setLinkMissed({ id: linked.id, what: linked.what });
      return;
    }
    settleQuestion(linked);
    setLinkMissed(null);
    if (!isBoardCard(holder)) setSelectedRunId(holder.run_id);
    // A card named itself opens as a card opened by hand: nothing in it to land on.
    setFocusQuestionId(holder.id === linked.id ? null : linked.id);
    showCard(holder.id, null, true);
  }, [linked, board, refresh, showCard]);

  // A card's file shown without its card, as after a relaunch, asks for it:
  // opened here, behind the file, it links the file to it again, and back
  // from the file is this card. A card the person has open stays open.
  const cardAsked = useAskedCard();
  useEffect(() => {
    if (cardAsked === null || board === null) return;
    settleAskedCard(cardAsked);
    if (openNow.current !== null) return;
    const held =
      board.cards.some((c) => c.id === cardAsked) ||
      board.free_cards.some((c) => c.id === cardAsked);
    if (held) showCard(cardAsked, null);
  }, [cardAsked, board, showCard]);

  // Back on the board, it is no longer missing: the notice would be untrue.
  useEffect(() => {
    if (linkMissed === null || board === null) return;
    if (cardHolding(board, linkMissed.id) !== undefined) setLinkMissed(null);
  }, [linkMissed, board]);

  const runCards =
    board === null || selectedRun === null
      ? 0
      : board.cards.filter((c) => c.run_id === selectedRun.runId).length;

  const cardShown = openCard !== null;
  useEffect(() => {
    onCardOpenChange?.(shown && (cardShown || creating));
    return () => onCardOpenChange?.(false);
  }, [cardShown, creating, shown, onCardOpenChange]);
  // The board gives its place to a card shown or a card being made.
  const away = cardShown || creating;
  const closeNew = (then: "button" | "notice"): void => {
    backFromNew.current = then;
    setCreating(false);
  };
  const closeCard = (): void => {
    setOpenCardId(null);
    setFocusQuestionId(null);
    // A tap brought the reader here from another screen; closing what it
    // opened is going back, as a back swipe says.
    if (cameByLink.current) {
      cameByLink.current = false;
      leaveLinkedQuestion();
    }
  };
  // Back, Escape and the back swipe: to the card open before this one, while
  // it is still on the board, else as closing it goes.
  const back = (): void => {
    const cards = board === null ? [] : [...board.cards, ...board.free_cards];
    for (let prev = trail.current.pop(); prev !== undefined; ) {
      if (cards.some((c) => c.id === prev)) {
        setFocusQuestionId(null);
        setOpenCardId(prev);
        return;
      }
      prev = trail.current.pop();
    }
    closeCard();
  };
  // Read by the board icon's answer, which runs outside a render.
  const searchOpenNow = useRef(false);
  const filterOnNow = useRef(false);
  filterOnNow.current = filter !== NO_FILTER;
  // The board icon: the board with nothing open over it, from its top. Says
  // whether anything had to move, so a second press can do what a press on a
  // board already home does (the desktop rail folds its sidebar).
  useBoardHome(() => {
    trail.current = [];
    // Home is not where a tapped push came from: closing a card later never
    // jumps back to that screen.
    forgetLinkedReturn();
    const searched = searchOpenNow.current || filterOnNow.current;
    setSearchOpen(false);
    setFilter(NO_FILTER);
    if (openNow.current === null && !creatingNow.current) {
      const root = rootRef.current;
      const scrolled = root !== null && scrolledFromTop(root);
      if (root !== null) scrollToTop(root);
      return searched || scrolled;
    }
    homeAsked.current = true;
    setCreating(false);
    setOpenCardId(null);
    setFocusQuestionId(null);
    return true;
  });

  // The search sits folded behind a magnifier in the header row and opens in
  // that row. Closing it clears what it held: a filter left
  // on with no search in sight would hide cards for no reason anyone sees.
  const [searchOpen, setSearchOpen] = useState(false);
  searchOpenNow.current = searchOpen;
  const searchButton = useRef<HTMLButtonElement | null>(null);
  const backToSearchButton = useRef(false);
  const canSearch = board !== null && view !== null && view.total > 0 && !away;
  const searching = canSearch && searchOpen;
  const closeSearch = (): void => {
    setFilter(NO_FILTER);
    setSearchOpen(false);
    backToSearchButton.current = true;
  };
  useLayoutEffect(() => {
    if (searching || !backToSearchButton.current) return;
    backToSearchButton.current = false;
    searchButton.current?.focus();
  }, [searching]);
  const newCard =
    board !== null && !away ? (
      <Button
        ref={newCardButton}
        variant="outline"
        size={isPhoneBuild() ? "touch" : "sm"}
        data-testid="kanban-new-card-open"
        className={NARROW_ICON_BUTTON}
        disabled={writesOff !== null}
        aria-describedby={writesOff === null ? undefined : WRITES_OFF_ID}
        onClick={() => {
          setNotice(null);
          setCreating(true);
        }}
      >
        <HugeiconsIcon icon={Add01Icon} aria-hidden="true" />
        {/* The header is one line on every width: on the narrowest board
            the button keeps its name and shows only its icon. */}
        <span className="sr-only @min-[18rem]:not-sr-only">New card</span>
      </Button>
    ) : null;
  // Which columns are hidden is said in the Columns list itself, so the
  // button carries no count that would widen the header past one line.
  const savedStatus =
    stale && board !== null ? (
      <p
        role="status"
        data-testid="kanban-stale"
        className="text-small text-muted-foreground"
      >
        {removed
          ? `Saved ${savedLabel(savedAt)}.`
          : boardError === null && !linkDown
            ? "Updating from your computer…"
            : linkDown
              ? `Saved ${savedLabel(savedAt)}. Not connected to your computer, so this may be out of date.`
              : `Saved ${savedLabel(savedAt)}. The board could not be read from your computer, so this may be out of date.`}
      </p>
    ) : null;
  const columnsButton =
    board !== null && !away ? (
      <Button
        variant="ghost"
        size={isPhoneBuild() ? "touch" : "sm"}
        data-testid="kanban-columns-open"
        aria-label="Columns"
        className={`@max-[22rem]:px-2 ${NARROW_ICON_BUTTON}`}
        ref={columnsButtonRef}
        onClick={(e) => openColumns(e.currentTarget)}
      >
        <HugeiconsIcon icon={LayoutTwoColumnIcon} aria-hidden="true" />
        <span className="sr-only @min-[22rem]:not-sr-only">Columns</span>
      </Button>
    ) : null;
  const layoutChoice =
    board !== null && !away ? (
      <BoardLayoutChoice value={layout} onChange={chooseLayout} />
    ) : null;
  return (
    <BoardContexts sessions={sessions} columns={board?.columns}>
      {/* Container queries, not viewport ones: the board lays out by its own
          box, which may be a sidebar in a wide window. A card shown is
          exactly as tall as that box, so only its own body scrolls. */}
      <div
        ref={rootRef}
        // On a phone with the keyboard up, the page gives way to a card as the
        // card's own header does (`phoneInputs.css`).
        data-board-page=""
        // The board's own size, when the person gave it one, reaches here.
        data-font-surface="board"
        // Clip, not hidden: a hidden overflow makes this box a scroller of its
        // own, which never scrolls, and the finder would stick to it instead
        // of to the view that does. A card shown or being made is exactly as
        // tall as the page and scrolls inside itself: clipped both ways, the
        // view around it has nothing to scroll, so neither the phone's focus
        // scroll nor a field brought above the keyboard can slide the page
        // and leave a gap under the card.
        // A card shown takes the whole place, edge to edge, under its own one
        // bar: no padding or gap round it.
        className={`flex ${away ? "h-dvh overflow-clip" : "min-h-dvh overflow-x-clip"} flex-col ${
          cardShown ? "" : "gap-4 p-4 @min-[48rem]:p-6"
        }`}
      >
        {/* The board's one header row: "Board", New card, the layout
          choice, Columns and a magnifier that opens the search in this
          row, with "Board" kept
          small beside it; with a card being made, a back
          arrow and no search. A card shown has its own one bar instead, so
          this row is not drawn over it. Held at the top while the
          board scrolls under it, on every size. Opaque, so no card shows
          through it. */}
        {!cardShown && (
          <header
            ref={setHeaderBar}
            data-board-header=""
            // Held while it takes no more than half the view: the search open
            // with its Filters at 200% zoom in a short panel scrolls away with
            // the board instead of hiding every card.
            data-sticky={headerSticks ? "" : undefined}
            className={`${headerSticks ? "sticky top-0 z-10" : ""} -mx-4 -mt-4 border-b bg-background px-4 py-2 @max-[20rem]:px-2 @max-[12rem]:px-0.5 @min-[48rem]:-mx-6 @min-[48rem]:-mt-6 @min-[48rem]:px-6`}
          >
            {/* One line on every width (developer: "Then header should
            always be just a single line no matter the device."). In a narrow
            panel the buttons give way first: New card and Columns show only
            their icons, the layout choice becomes one small button, and the
            gaps and side room close up, so the board's name stays whole. In a
            smaller split the tools scroll between the title and the view menu. */}
            <div
              data-board-header-row=""
              className="flex min-h-11 min-w-0 flex-nowrap items-center gap-x-2 @max-[20rem]:gap-x-1 @max-[12rem]:gap-x-0"
            >
              {creating ? (
                <BackArrow
                  data-testid="kanban-card-back"
                  onBack={() => closeNew("button")}
                  className="ml-0"
                />
              ) : null}
              {searching && board !== null && view !== null ? (
                <div className="min-w-0 flex-[1_1_16rem]">
                  <BoardFinder
                    sort={shownSort}
                    onSort={chooseSort}
                    filter={filter}
                    onFilter={setFilter}
                    columns={board.columns}
                    authors={authors}
                    shown={view.shown}
                    total={view.total}
                    mode={searchMode}
                    modes={search.modes}
                    onMode={(next) => {
                      setModeNotice(null);
                      setSearchMode(next);
                      setMeaningChosen(next !== "keyword");
                    }}
                    searching={search.searching}
                    line={meaningChosen}
                    news={{
                      modeNotice,
                      searchError: search.error,
                      gettingReady: search.gettingReady,
                      meaningFailed: search.meaningFailed,
                      onRetryMeaning: search.retryMeaning,
                    }}
                    lead={
                      // The page title at the section size while the search
                      // shares its row, kept small beside it:
                      // the finder needs the room.
                      <h1 className="shrink-0 text-section">
                        {VIEW_NAME.kanban}
                      </h1>
                    }
                    onClose={closeSearch}
                  />
                </div>
              ) : (
                // The board's own controls are a container of their own, so
                // their width steps count the app's buttons beside them: the
                // room the sidebar's Expand or the main area's More leaves is
                // the room they lay out by.
                <div
                  data-board-header-own=""
                  className="@container flex min-h-11 min-w-0 flex-1 flex-nowrap items-center gap-x-2 @max-[20rem]:gap-x-1 @max-[12rem]:gap-x-0"
                >
                  {/* The panel's title, the size of every panel's. */}
                  <h1
                    data-panel-title=""
                    className="shrink-0 text-panel tracking-tight"
                  >
                    {VIEW_NAME.kanban}
                  </h1>
                  {/* A browser may leave a partly visible button clipped on Tab. */}
                  <fieldset
                    aria-label="Board tools"
                    className="flex min-w-0 flex-1 items-center gap-x-1 overflow-x-auto @max-[9rem]:px-1 @min-[18rem]:contents"
                    onFocus={({ currentTarget, target }) => {
                      if (currentTarget.scrollWidth > currentTarget.clientWidth)
                        target.scrollIntoView({
                          block: "nearest",
                          inline: "center",
                        });
                    }}
                  >
                    {newCard}
                    <div className="ml-auto flex min-h-11 shrink-0 flex-nowrap items-center justify-end gap-1">
                      {layoutChoice}
                      {columnsButton}
                      {canSearch ? (
                        <Button
                          ref={searchButton}
                          variant="ghost"
                          size="icon-touch"
                          aria-label="Search cards"
                          className={NARROW_ICON_BUTTON}
                          aria-expanded={false}
                          data-testid="kanban-search-open"
                          onClick={() => setSearchOpen(true)}
                        >
                          <HugeiconsIcon
                            icon={Search01Icon}
                            aria-hidden="true"
                          />
                        </Button>
                      ) : null}
                    </div>
                  </fieldset>
                </div>
              )}
              {/* The app's own buttons. Drawn only when there are some: an
                empty box would still take the row's gap from the open
                search, and the narrowest finder needs every pixel of the one
                line. In a panel under 20rem their words give way, so the
                board's name keeps its room. */}
              {actions != null && (
                <div className="ml-auto flex min-h-11 shrink-0 flex-nowrap items-center justify-end gap-1 @max-[20rem]:[&_[data-frame-word]]:hidden">
                  {actions}
                </div>
              )}
            </div>
          </header>
        )}

        {sortedRuns.length > 0 && (
          <div hidden={away} className="flex flex-wrap items-center gap-3">
            <Select
              value={selectedRunId ?? ""}
              onValueChange={setSelectedRunId}
            >
              <SelectTrigger
                aria-label="Select run"
                className="w-full @min-[40rem]:w-80"
                data-testid="kanban-run-select"
              >
                <SelectValue placeholder="Select a run" />
              </SelectTrigger>
              <SelectContent>
                {sortedRuns.map((run) => {
                  const started = startedAtLabel(run.startedTsMs);
                  return (
                    <SelectItem
                      key={run.runId}
                      value={run.runId}
                      data-run-status={run.status ?? undefined}
                    >
                      <span className="mr-2">{run.workflow ?? run.runId}</span>
                      {run.workflow !== null && (
                        <span className="mr-2 font-mono text-muted-foreground">
                          {shortRunId(run.runId)}
                        </span>
                      )}
                      <span className="mr-2 text-muted-foreground">
                        {run.status ?? "status unknown"}
                      </span>
                      {started !== "" && (
                        <span className="text-muted-foreground">{started}</span>
                      )}
                    </SelectItem>
                  );
                })}
              </SelectContent>
            </Select>
            {selectedRun?.status != null && (
              <StatusBadge status={selectedRun.status} />
            )}
          </div>
        )}

        {/* Always mounted: a live region inserted with its text is not announced. */}
        <p
          ref={noticeRef}
          role="status"
          tabIndex={-1}
          data-testid="kanban-notice"
          className={
            notice === null
              ? "sr-only"
              : // A card's title may be one unbroken word, which must break
                // rather than run past the board's edge. Its focus ring keeps
                // clear of the words: drawn inside the side room a shown card
                // gives it, else just outside the box the board pads.
                `wrap-anywhere text-body focus-visible:outline-2 focus-visible:outline-ring ${
                  cardShown
                    ? `${CARD_LINE_ROOM} focus-visible:-outline-offset-2`
                    : "focus-visible:outline-offset-2"
                }`
          }
        >
          {notice}
        </p>

        {/* Names are an open registry, so an unseeded one is the user's own and
          its lifecycle meaning is theirs to know — say so instead of guessing. */}
        {selectedRun?.status === "unknown" && (
          <p
            hidden={away}
            className="text-muted-foreground"
            data-testid="kanban-status-unknown"
          >
            Status unknown.
            <br />
            This run used an event name Hylla does not know.
          </p>
        )}

        {/* With a card shown it is said inside the card's own scrolling part
          instead: above the card it takes the room the thread and the reply
          box need, and on a small phone pushes the box off the screen. */}
        <BoardTransferStatus />
        {!cardShown && (
          <LoadError
            stopped={retryStopped}
            onRetry={retryStopped ? () => void retry() : undefined}
            testId="kanban-error"
            title={BOARD_DOWN}
            error={boardDown}
          />
        )}

        {/* A board saved on this device, or kept while the link is lost or a
          read fails, is said to be the saved one until it matches the
          computer's again. */}
        {!cardShown && savedStatus}
        {/* The owner's keeping could not be honoured: said, so a board missing
          when away later is never a surprise. */}
        {keepProblem !== null && (
          <Alert
            variant="destructive"
            data-tone="error"
            data-testid="kanban-keep-problem"
          >
            <AlertTitle>The board is not saved on this device</AlertTitle>
            <AlertDescription>{keepProblem}</AlertDescription>
          </Alert>
        )}
        {/* What every switched-off change on the board names as its reason. */}
        {writesOff !== null && (
          <WritesOffNote
            id={WRITES_OFF_ID}
            text={writesOff}
            data-testid="kanban-writes-off"
            // A card shown says it in its own reply box's place.
            hidden={cardShown}
          />
        )}

        {linkMissed !== null && (
          <Alert
            variant="destructive"
            data-tone="error"
            data-testid="kanban-link-missed"
            className="flex items-center gap-2"
          >
            <AlertTitle className="flex-1">
              That {linkMissed.what} isn't on the board.
            </AlertTitle>
            <Button
              size="sm"
              variant="outline"
              onClick={() => setLinkMissed(null)}
            >
              Dismiss
            </Button>
          </Alert>
        )}

        {/* A marked copy a kill or a "later" left on the phone. */}
        {isPhoneBuild() && !away && (
          <UnsentMarkup
            onOpenCard={(cardId) => {
              setNotice(null);
              setFocusQuestionId(null);
              showCard(cardId, null);
            }}
          />
        )}

        {!cardShown && (
          <LoadError
            testId="kanban-feed-error"
            title={FEED_DOWN}
            error={feedDown}
          />
        )}

        {loading && (
          <div
            className="flex flex-1 items-center justify-center"
            role="status"
            aria-label="Loading runs"
          >
            <Spinner className="size-6" />
          </div>
        )}

        {/* Outside the board strip: an empty board has columns to hide too. */}
        {allHidden && (
          <div
            hidden={away}
            data-testid="kanban-all-hidden"
            className="flex flex-col items-start gap-2 text-body text-muted-foreground"
          >
            <p>
              Every column is hidden.
              <br />
              Show one to see its cards.
            </p>
            <Button
              variant="outline"
              size="touch"
              onClick={(e) => openColumns(e.currentTarget)}
            >
              Show columns
            </Button>
          </div>
        )}

        {/* An empty board says what to do; with cards but no run, only that
            no run has started. Every column hidden says so above instead. */}
        {board !== null &&
          sortedRuns.length === 0 &&
          (boardCards === 0 && !archivedShown ? (
            !allHidden && (
              <div
                hidden={away}
                className="flex flex-col items-start gap-1 text-body text-muted-foreground"
                data-testid="kanban-empty"
                data-empty-board=""
              >
                <p>No cards yet.</p>
                <p>Make one with New card.</p>
              </div>
            )
          ) : (
            <p
              hidden={away}
              className="text-muted-foreground"
              data-testid="kanban-empty"
            >
              No workflow runs yet.
            </p>
          ))}

        {/* Board cards need no run, so the strip shows whenever either exists.
          An open card keeps it mounted too, hidden: the way back finds it as
          it was, and the last card on the board, archived by someone else,
          must not take the board away under it. */}
        {board !== null &&
          (selectedRun !== null ||
            boardCards > 0 ||
            archivedShown ||
            openCard !== null) && (
            <div
              hidden={away}
              className="flex min-h-0 flex-1 flex-col gap-3"
              data-testid="kanban-board"
            >
              {moveError !== null && (
                <Alert
                  variant="destructive"
                  data-tone="error"
                  data-testid="kanban-move-error"
                  // In a narrow panel Dismiss drops below the words rather
                  // than squeeze them into a column one word wide.
                  className="flex flex-wrap items-start gap-2"
                >
                  <div className="min-w-[min(100%,14rem)] flex-1">
                    <AlertTitle>{moveError.title}</AlertTitle>
                    <AlertDescription>{moveError.reason}</AlertDescription>
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => setMoveError(null)}
                  >
                    Dismiss
                  </Button>
                </Alert>
              )}
              {layout === "flow" ? (
                <BoardFlowPane
                  flow={flow}
                  label="Flow of the board's cards"
                  direction={flowDirection}
                  onDirectionChange={chooseFlowDirection}
                  onOpen={(cardId) => {
                    setNotice(null);
                    setFocusQuestionId(null);
                    // The way back focuses the box the card was opened from,
                    // while the flow still draws it.
                    const from = document.activeElement;
                    showCard(
                      cardId,
                      from instanceof HTMLButtonElement &&
                        from.closest("[data-flow-node]") !== null
                        ? from
                        : null,
                    );
                  }}
                />
              ) : (
                <KanbanBoardView
                  board={board}
                  shown={view?.board}
                  marks={view?.marks}
                  within={view?.within}
                  onlyColumn={filter.column}
                  runId={shownRunId}
                  reveal={reveal}
                  seen={seen}
                  onMoveCard={moveCard}
                  onNotMoved={setNotice}
                  archivedLane={archivedLane}
                  onOpenCard={(cardId, button) => {
                    // The notice reports the last thing done; opening a card moves on.
                    setNotice(null);
                    setFocusQuestionId(null);
                    showCard(cardId, button);
                  }}
                />
              )}

              {selectedRun !== null && runCards === 0 && (
                <p
                  className="text-muted-foreground"
                  data-testid="kanban-guidance"
                >
                  This run has no cards yet — the board fills as its steps are
                  projected into the work graph.
                </p>
              )}
            </div>
          )}

        {board !== null && (
          <BoardColumns
            client={seam}
            columns={board.columns}
            archivedShown={board.archived_lane_shown === true}
            archivedCount={archivedCount}
            writesOff={writesOff}
            open={columnsOpen}
            onOpenChange={setColumnsOpen}
            returnFocus={columnsReturn}
            onChanged={() => void refresh()}
          />
        )}

        {creating && board !== null && (
          <fieldset
            disabled={writesOff !== null}
            aria-describedby={writesOff === null ? undefined : WRITES_OFF_ID}
            className="contents"
          >
            <NewCardPanel
              client={seam}
              columns={board.columns}
              person={board.person ?? null}
              recipientsDefault={board.recipients_default}
              participants={board.participants}
              aliases={board.aliases}
              onClose={() => closeNew("button")}
              onCreated={(title, _cardId, told) => {
                setNotice(withNotHeld(`Created “${title}”.`, told));
                closeNew("notice");
                refresh();
              }}
            />
          </fieldset>
        )}

        {/* Always mounted, as the board is: what was said on a card stays said
          when the reader comes back to it. */}
        <KanbanCardDetail
          card={openCard}
          threadLoaded={threadLoaded}
          gone={openCardGone}
          goneAs={openCardGoneAs}
          {...openThreadNotice(threadFailures, threadWaits, threadNoticeId)}
          onThreadRetry={() => openCardId !== null && readThread(openCardId)}
          columns={board?.columns}
          kinds={board?.card_kinds}
          person={board?.person ?? null}
          recipientsDefault={board?.recipients_default}
          participants={board?.participants}
          aliases={board?.aliases}
          boardCards={allCards}
          client={seam}
          focusQuestionId={focusQuestionId}
          onClose={back}
          barEnd={actions}
          onAnswered={refresh}
          onDeleted={(title) => {
            closedOnTakeOff.current = true;
            setNotice(`Deleted “${title}”.`);
            setOpenCardId(null);
            setFocusQuestionId(null);
            refresh();
          }}
          onArchived={(title) => {
            closedOnTakeOff.current = true;
            setNotice(`Archived “${title}”.`);
            setOpenCardId(null);
            setFocusQuestionId(null);
            refresh();
          }}
          onMoved={refresh}
          onOpenFile={onOpenFile}
          shown={shown}
          onStale={refresh}
          reads={reads}
          misses={misses}
          boardError={boardError}
          savedStatus={savedStatus}
          loadFailed={boardDown}
          retryBoard={retryStopped ? () => void retry() : undefined}
          feedFailed={feedDown}
          writesOff={writesOff}
        />
      </div>
    </BoardContexts>
  );
}
