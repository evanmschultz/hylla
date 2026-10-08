/**
 * Kanban board UI, mounted in the app or by the standalone `main.tsx`. The board is a
 * projection of the work graph ({@link useKanbanBoard}, DL-336) with columns
 * taken from the declaration (DL-312); run lifecycle status comes from the
 * durable event log ({@link useWorkflowEvents}), since the run node carries none.
 *
 * WHY a run selector THEN a per-run board: `step_key` is unique only WITHIN a
 * run, so the strip shows ONE run's cards and never bleeds another run's in.
 *
 * ERROR SURFACE (HYLLA.md §9): a rejected poll on either feed renders as a
 * `[role="alert"][data-tone="error"]` banner — never console-only. The pollers
 * keep retrying, so the banner clears itself on the next successful poll.
 */

import { Alert, AlertTitle } from "@/components/ui/alert";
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
import { BackArrow } from "@/devOptions/UiOptionParts";
import {
  setBoardLinkSlot,
  setSearchOpen,
  useSearchOpen,
  useUiOptions,
} from "@/devOptions/uiOptions";
import {
  createHyllaClient,
  type HyllaClient,
  type KanbanBoard,
} from "@/lib/hylla";
import {
  leaveLinkedQuestion,
  settleQuestion,
  useLinkedQuestion,
} from "@/lib/questionLink";
import { linkStatus, onLinkStatusChange } from "@/lib/remote/linkStatus";
import { VIEW_NAME } from "@/lib/viewNames";
import type { LinkedFile } from "@/modules/editor/lib/linkedFiles";
import {
  dropAnsweredQuestions,
  dropOpenedQuestions,
} from "@/modules/notices/bell";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  Add01Icon,
  Cancel01Icon,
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
import { BoardFinder } from "./BoardFinder";
import { isBoardCard, type RunStatus, type RunSummary } from "./board";
import {
  type BoardFilter,
  cardAuthors,
  compareCards,
  NO_FILTER,
  viewBoard,
} from "./boardView";
import { KanbanBoardView, NEW_WORDS, UnseenBubble } from "./KanbanBoardView";
import {
  type DetailCard,
  KanbanCardDetail,
  lostThread,
} from "./KanbanCardDetail";
import { keepScroll } from "./keepScroll";
import { LoadFailed } from "./LoadFailed";
import { NewCardPanel } from "./NewCard";
import {
  countCommentsOnce,
  forgetClosed,
  markSeen,
  openOn,
  unseenOn,
  useSeenQuestions,
} from "./seen";
import { useBoardSort } from "./useBoardSort";
import { useKanbanBoard } from "./useKanbanBoard";
import { useWorkflowEvents } from "./useWorkflowEvents";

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

/**
 * How many cards "Waiting on you" lists before "+N more" (DL-517 item 2): a
 * long list would push the board itself off screen.
 */
export const WAITING_SHOWN = 3;

/** A card's own button in the board's columns, by the card's id. */
function cardOnBoard(root: HTMLElement, cardId: string): HTMLElement | null {
  for (const el of root.querySelectorAll<HTMLElement>(
    "[data-column] [data-board-card-id], [data-column] [data-card-id]",
  )) {
    if ((el.dataset.boardCardId ?? el.dataset.cardId) === cardId) return el;
  }
  return null;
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
        startedTsMs: 0,
      },
  );
  return merged.sort((a, b) => b.lastTsMs - a.lastTsMs);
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
 * @param onOpenFile opens a file where every file in the app opens (DL-456);
 *   absent where the board runs alone, which then says it cannot open one
 * @param shown whether the board is on screen now. A board kept behind
 *   another tab takes no back gesture: back belongs to what is in front.
 */
export default function KanbanPage({
  client,
  actions,
  onOpenFile,
  shown = true,
}: {
  client?: HyllaClient;
  actions?: ReactNode;
  onOpenFile?: (path: string, linked: LinkedFile) => void;
  shown?: boolean;
} = {}): ReactElement {
  // One seam for the feeds and the answer box, so all three reach one backend.
  const [seam] = useState(() => client ?? createHyllaClient());
  const { runs, error: feedError, events } = useWorkflowEvents(seam);
  // Without a seam of the caller's own, the board comes from the app's shared
  // reader, which the desktop's notices read through too: one poll, not two.
  const {
    board,
    error: boardError,
    reads,
    misses,
    refresh,
  } = useKanbanBoard(client);
  const loading = board === null && boardError === null;
  // On the phone a read fails because the link to the computer is down, and
  // the link's own band or dot already says so: the board says nothing more.
  const linkDown = useSyncExternalStore(
    onLinkStatusChange,
    () => linkStatus() === "lost",
  );
  const boardFail = linkDown ? null : boardError;
  const feedFail = linkDown ? null : feedError;
  // THROWAWAY (dev options build): see the C option below.
  const uiOpt = useUiOptions();
  const searchOpen = useSearchOpen();
  const focusSearchOnOpen = useRef(false);

  // By id, so each poll's fresh card replaces the one shown.
  const [openCardId, setOpenCardId] = useState<string | null>(null);
  const opener = useRef<HTMLButtonElement | null>(null);
  // The question a tapped push named: its card opens on it.
  const [focusQuestionId, setFocusQuestionId] = useState<string | null>(null);
  const [linkMissed, setLinkMissed] = useState(false);
  // What the board last did at the developer's hand, said where focus lands.
  const [notice, setNotice] = useState<string | null>(null);
  const noticeRef = useRef<HTMLParagraphElement | null>(null);
  // The person is making a card, in the board's own place as a card is shown.
  const [creating, setCreating] = useState(false);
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
  const read: DetailCard | null =
    openCardId === null || board === null
      ? null
      : (board.cards.find((c) => c.id === openCardId) ??
        board.free_cards.find((c) => c.id === openCardId) ??
        null);
  // A card the person has open never closes because the board changed under
  // it: archived or deleted by someone else, it leaves the board and stays on
  // screen as it last was, with what was typed into it. Only the person
  // closes it.
  const [lastOpen, setLastOpen] = useState<DetailCard | null>(null);
  // A read that holds the card with less of its thread was taken while the
  // card was being deleted (`lostThread`). Shown, it would take the answer
  // box and its text off the screen, and be the card kept once it is gone.
  const onBoard =
    read !== null && lastOpen?.id === read.id && lostThread(lastOpen, read)
      ? lastOpen
      : read;
  // Kept in step while rendering, so no frame shows the card missing.
  if (openCardId === null) {
    if (lastOpen !== null) setLastOpen(null);
  } else if (onBoard !== null && onBoard !== lastOpen) setLastOpen(onBoard);
  const kept = lastOpen?.id === openCardId ? lastOpen : null;
  const openCard = onBoard ?? kept;
  const openCardGone = board !== null && onBoard === null && kept !== null;
  const shownId = openCard?.id ?? null;

  // A card is shown in the board's own place (DL-460). The board stays mounted
  // and hidden behind it, and its scroll is kept for the way back.
  const rootRef = useRef<HTMLDivElement | null>(null);
  const restoreScroll = useRef<
    ((anchorNow: HTMLElement | null) => void) | null
  >(null);
  // The card on screen as of the last paint; null while the board is.
  const lastShown = useRef<string | null>(null);
  const showCard = useCallback(
    (cardId: string, from: HTMLButtonElement | null): void => {
      // A card opened from another card keeps the board's place from
      // before the first.
      const root = rootRef.current;
      if (lastShown.current === null && root !== null) {
        restoreScroll.current = keepScroll(root, cardOnBoard(root, cardId));
      }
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
    const onBoard =
      rootRef.current === null ? null : cardOnBoard(rootRef.current, left);
    restoreScroll.current?.(onBoard);
    restoreScroll.current = null;
    // The card the view closed on is gone, so focus goes where that is said.
    if (closedOnTakeOff.current) {
      closedOnTakeOff.current = false;
      noticeRef.current?.focus({ preventScroll: true });
      return;
    }
    // Opened by a link, or from a list it has since left: the card itself.
    const back = opener.current?.isConnected ? opener.current : onBoard;
    back?.focus({ preventScroll: true });
  }, [shownId]);

  // Back on the board from making a card: focus where the reader was, or on
  // the line saying the card was made. Before paint, as the way back from a
  // card is.
  useLayoutEffect(() => {
    if (creating) return;
    const to = backFromNew.current;
    backFromNew.current = null;
    if (to === "notice") noticeRef.current?.focus({ preventScroll: true });
    else if (to === "button") newCardButton.current?.focus();
  }, [creating]);

  // What this reader has seen, so a card asking something new, or holding a
  // comment someone else wrote, wears a bubble. Opening a card sees its
  // questions and comments and takes their notices out of the bell; a re-read
  // while it is open sees any it gained.
  const seen = useSeenQuestions();
  useEffect(() => {
    if (openCard === null) return;
    markSeen(openOn(openCard));
    dropOpenedQuestions([
      ...openCard.questions.map((q) => q.id),
      ...openCard.comments.map((c) => c.id),
    ]);
  }, [openCard]);
  // Before paint, so the comments already on the board when this device
  // first reads it never flash a bubble.
  useLayoutEffect(() => {
    if (board !== null) countCommentsOnce(board);
  }, [board]);
  // Each read: what is answered leaves the bell, and what is no longer open
  // is forgotten, so the seen list never outgrows the board.
  useEffect(() => {
    if (board === null) return;
    dropAnsweredQuestions(board);
    forgetClosed(
      new Set([...board.cards, ...board.free_cards].flatMap(openOn)),
    );
  }, [board]);
  const boardCards = board?.free_cards.length ?? 0;
  const [sort, setSort] = useBoardSort();
  const [filter, setFilter] = useState<BoardFilter>(NO_FILTER);
  // Filters never hide what waits on the developer; only the order follows the sort.
  const waiting = (board?.free_cards ?? [])
    .map((card) => ({
      card,
      open: card.questions.filter((q) => q.answers.length === 0).length,
    }))
    .filter(({ open }) => open > 0)
    .sort((a, b) => compareCards(sort)(a.card, b.card));
  const [allWaiting, setAllWaiting] = useState(false);
  const waitingShown = allWaiting ? waiting : waiting.slice(0, WAITING_SHOWN);
  const waitingMore = waiting.length - WAITING_SHOWN;

  // Newest-first (recency = `lastTsMs`) — the selector lists the freshest run at
  // the top and drives the default selection.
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
    () => (board === null ? null : viewBoard(board, shownRunId, sort, filter)),
    [board, shownRunId, sort, filter],
  );
  const authors = useMemo(
    () => (board === null ? [] : cardAuthors(board, shownRunId)),
    [board, shownRunId],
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
    // A comment's push opens the card it is on, as a question's does.
    const holder = [...board.cards, ...board.free_cards].find(
      (c) =>
        c.questions.some((q) => q.id === linked.id) ||
        c.comments.some((e) => e.id === linked.id),
    );
    if (holder === undefined) {
      if (board === boardAtTap.current.board) return;
      settleQuestion(linked);
      setLinkMissed(true);
      return;
    }
    settleQuestion(linked);
    setLinkMissed(false);
    if (!isBoardCard(holder)) setSelectedRunId(holder.run_id);
    setFocusQuestionId(linked.id);
    showCard(holder.id, null);
  }, [linked, board, refresh, showCard]);

  const runCards =
    board === null || selectedRun === null
      ? 0
      : board.cards.filter((c) => c.run_id === selectedRun.runId).length;

  const cardShown = openCard !== null;
  // The board gives its place to a card shown or a card being made.
  const away = cardShown || creating;
  const closeNew = (then: "button" | "notice"): void => {
    backFromNew.current = then;
    setCreating(false);
  };
  const closeCard = (): void => {
    setOpenCardId(null);
    setFocusQuestionId(null);
    // A tap brought the reader here from another screen; closing
    // what it opened is going back, as a back swipe says.
    if (focusQuestionId !== null) leaveLinkedQuestion();
  };
  // THROWAWAY (dev options build): the board's one sticky header row
  // (DL-557): Board, New card and a magnifier that opens the full search in
  // the row itself; a back arrow and no search while a card is open. C picks
  // how the opened row looks: C1 the search takes the title's place, C2 it
  // sits beside the title, made small.
  const opt = uiOpt;
  const rowMode = opt !== null;
  const titleElsewhere = opt !== null && isPhoneBuild() && opt.A !== 1;
  const canSearch = board !== null && view !== null && view.total > 0 && !away;
  const searching = rowMode && canSearch && searchOpen;
  const openSearch = (): void => {
    focusSearchOnOpen.current = true;
    setSearchOpen(true);
  };
  const closeSearch = (): void => {
    focusSearchOnOpen.current = false;
    setSearchOpen(false);
  };
  const heading = titleElsewhere ? (
    <h1 className="sr-only">{VIEW_NAME.kanban}</h1>
  ) : (
    <h1 className="text-2xl font-semibold tracking-tight">
      {VIEW_NAME.kanban}
    </h1>
  );
  const rowHeading =
    searching && opt?.C === 1 ? (
      <h1 className="sr-only">{VIEW_NAME.kanban}</h1>
    ) : searching ? (
      <h1 className="shrink-0 text-base font-semibold">{VIEW_NAME.kanban}</h1>
    ) : (
      heading
    );
  const newCard =
    board !== null && !away ? (
      <Button
        ref={newCardButton}
        variant="outline"
        size={isPhoneBuild() ? "touch" : "sm"}
        data-testid="kanban-new-card-open"
        onClick={() => {
          setNotice(null);
          setCreating(true);
        }}
      >
        <HugeiconsIcon icon={Add01Icon} aria-hidden="true" />
        New card
      </Button>
    ) : null;
  const headerRow = rowMode ? (
    <header
      data-board-header=""
      // Sticky on every size, the row the board scrolls under (DL-557 item
      // 2). Opaque, so no card shows through it.
      className="sticky top-0 z-10 -mx-4 -mt-4 border-b bg-background px-4 py-2 @min-[48rem]:-mx-6 @min-[48rem]:-mt-6 @min-[48rem]:px-6"
    >
      {/* Wraps rather than squeezes. A narrow view folds its own actions
          into their one menu (`useNarrowView`), so that menu stays on the
          row beside the search. */}
      <div className="flex min-h-11 flex-wrap items-start gap-x-2">
        {away ? (
          <BackArrow
            onBack={creating ? () => closeNew("button") : closeCard}
            className="ml-0"
          />
        ) : null}
        <div
          className={`flex min-h-11 min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 ${searching ? "basis-[min(calc(100%-2.5rem),24rem)]" : ""}`}
        >
          {searching && board !== null && view !== null ? (
            <div className="min-w-0 flex-1">
              <BoardFinder
                sort={sort}
                onSort={setSort}
                filter={filter}
                onFilter={setFilter}
                columns={board.columns}
                authors={authors}
                shown={view.shown}
                total={view.total}
                autoFocus={focusSearchOnOpen.current}
                lead={rowHeading}
                afterField={
                  <Button
                    variant="ghost"
                    size="icon-touch"
                    aria-label="Close search"
                    onClick={closeSearch}
                  >
                    <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
                  </Button>
                }
              />
            </div>
          ) : (
            <>
              {rowHeading}
              {away ? null : newCard}
            </>
          )}
        </div>
        {/* B2: the Connected word folds in here, at the row's end. */}
        <div
          ref={shown === false ? undefined : setBoardLinkSlot}
          className="flex min-h-11 shrink-0 items-center empty:hidden"
        />
        {searching ? null : canSearch ? (
          <Button
            variant="ghost"
            size="icon-touch"
            aria-label="Search cards"
            aria-expanded={false}
            onClick={openSearch}
          >
            <HugeiconsIcon
              icon={Search01Icon}
              size="1.25rem"
              aria-hidden="true"
            />
          </Button>
        ) : null}
        {actions ? (
          <div className="ml-auto flex min-h-11 shrink-0 flex-wrap items-center gap-1">
            {actions}
          </div>
        ) : null}
      </div>
    </header>
  ) : null;
  return (
    // Container queries, not viewport ones: the board lays out by its own box,
    // which may be a sidebar in a wide window. A card shown is exactly as tall
    // as that box, so only its own body scrolls.
    <div
      ref={rootRef}
      // On a phone with the keyboard up, the page gives way to a card as the
      // card's own header does (`phoneInputs.css`).
      data-board-page=""
      // Clip, not hidden: a hidden overflow makes this box a scroller of its
      // own, which never scrolls, and the finder would stick to it instead
      // of to the view that does. A card shown or being made is exactly as
      // tall as the page and scrolls inside itself: clipped both ways, the
      // view around it has nothing to scroll, so neither the phone's focus
      // scroll nor a field brought above the keyboard can slide the page
      // and leave a gap under the card.
      className={`flex ${away ? "h-dvh overflow-clip" : "min-h-dvh overflow-x-clip"} flex-col gap-4 p-4 @min-[48rem]:p-6`}
    >
      {headerRow}
      <header
        hidden={rowMode && sortedRuns.length === 0}
        className="flex flex-wrap items-center gap-3"
      >
        {rowMode ? null : actions ? (
          // Wraps rather than shrinks: in a narrow place the controls drop
          // below the heading, and the heading is never squeezed away.
          <div className="flex w-full flex-wrap items-center gap-x-2 gap-y-1">
            {heading}
            {newCard}
            <div className="ml-auto flex flex-wrap items-center gap-1">
              {actions}
            </div>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            {heading}
            {newCard}
          </div>
        )}
        {sortedRuns.length > 0 && (
          <>
            <Select
              value={selectedRunId ?? undefined}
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
          </>
        )}
      </header>

      {/* Under the heading, above what waits on the developer, and held at
          the top while the board scrolls under it (DL-517). Opaque, so no
          card shows through it. */}
      {board !== null && view !== null && view.total > 0 && !rowMode && (
        <div
          hidden={away}
          data-testid="kanban-finder-bar"
          className="sticky top-0 z-10 -mx-4 border-b bg-background px-4 py-2 @min-[48rem]:-mx-6 @min-[48rem]:px-6"
        >
          <BoardFinder
            sort={sort}
            onSort={setSort}
            filter={filter}
            onFilter={setFilter}
            columns={board.columns}
            authors={authors}
            shown={view.shown}
            total={view.total}
          />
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
            : "text-sm font-medium focus-visible:outline-2 focus-visible:outline-ring"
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

      {/* Said once, for both feeds. With a card shown it is said inside the
          card's own scrolling part instead: above the card it took the room
          the reply box needs, and pushed the box off a small phone. */}
      {away ? null : (
        <LoadFailed testId="kanban-error" board={boardFail} feed={feedFail} />
      )}

      {linkMissed && (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="kanban-link-missed"
          className="flex items-center gap-2"
        >
          <AlertTitle className="flex-1">
            That question isn't on the board.
          </AlertTitle>
          <Button
            size="sm"
            variant="outline"
            onClick={() => setLinkMissed(false)}
          >
            Dismiss
          </Button>
        </Alert>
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

      {/* The strip can put a question's column off-screen on a phone, so what
          waits on the developer is named up top, one action each. */}
      {waiting.length > 0 && (
        <section
          hidden={away}
          aria-labelledby="kanban-waiting-title"
          data-testid="kanban-waiting"
          className="flex flex-col gap-2"
        >
          <h2 id="kanban-waiting-title" className="text-base font-medium">
            Waiting on you
          </h2>
          <ul id="kanban-waiting-list" className="flex flex-wrap gap-2">
            {waitingShown.map(({ card, open }) => {
              const unseen = unseenOn(card, seen);
              return (
                <li key={card.id}>
                  <Button
                    variant="outline"
                    data-waiting-card-id={card.id}
                    aria-label={`${card.title}, ${open} open${unseen ? NEW_WORDS : ""}`}
                    onClick={(e) => {
                      setNotice(null);
                      setFocusQuestionId(null);
                      showCard(card.id, e.currentTarget);
                    }}
                    className="relative h-auto max-w-full whitespace-normal text-left"
                  >
                    {unseen && <UnseenBubble />}
                    <span className="break-words" data-waiting-title>
                      {card.title}
                    </span>
                    <Badge variant="secondary">{open} open</Badge>
                  </Button>
                </li>
              );
            })}
            {waitingMore > 0 && (
              <li>
                <Button
                  variant="ghost"
                  size="touch"
                  aria-expanded={allWaiting}
                  aria-controls="kanban-waiting-list"
                  data-testid="kanban-waiting-more"
                  onClick={() => setAllWaiting((v) => !v)}
                >
                  {allWaiting ? "Show fewer" : `+${waitingMore} more`}
                </Button>
              </li>
            )}
          </ul>
        </section>
      )}

      {board !== null && sortedRuns.length === 0 && (
        <p
          hidden={away}
          className="text-muted-foreground"
          data-testid="kanban-empty"
        >
          No workflow runs yet.
        </p>
      )}

      {/* Board cards need no run, so the strip shows whenever either exists.
          An open card keeps it mounted too, hidden: the way back finds it as
          it was, and the last card on the board, archived by someone else,
          must not take the board away under it. */}
      {board !== null &&
        (selectedRun !== null || boardCards > 0 || openCard !== null) && (
          <div
            hidden={away}
            className="flex min-h-0 flex-1 flex-col gap-3"
            data-testid="kanban-board"
          >
            <KanbanBoardView
              board={board}
              shown={view?.board}
              onlyColumn={filter.column}
              runId={shownRunId}
              seen={seen}
              onOpenCard={(cardId, button) => {
                // The notice reports the last thing done; opening a card moves on.
                setNotice(null);
                setFocusQuestionId(null);
                showCard(cardId, button);
              }}
            />

            {selectedRun !== null && runCards === 0 && (
              <p
                className="text-muted-foreground"
                data-testid="kanban-guidance"
              >
                This run has no cards yet — the board fills as its steps are
                projected into the work graph.
              </p>
            )}

            <footer
              // THROWAWAY (dev options build): hidden from judged shots.
              hidden={rowMode}
              className="text-xs text-muted-foreground"
              data-testid="kanban-footer"
            >
              events: {events.length} · runs: {sortedRuns.length} · cards:{" "}
              {runCards} · board cards: {boardCards}
            </footer>
          </div>
        )}

      {creating && board !== null && (
        <NewCardPanel
          client={seam}
          columns={board.columns}
          onClose={() => closeNew("button")}
          onCreated={(title) => {
            setNotice(`Created “${title}”.`);
            closeNew("notice");
            refresh();
          }}
        />
      )}

      {/* Always mounted, as the board is: what was said on a card stays said
          when the reader comes back to it. */}
      <KanbanCardDetail
        card={openCard}
        gone={openCardGone}
        columns={board?.columns}
        client={seam}
        focusQuestionId={focusQuestionId}
        onClose={closeCard}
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
        loadFailed={boardFail}
      />
    </div>
  );
}
