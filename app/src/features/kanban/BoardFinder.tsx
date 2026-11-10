/**
 * Search stays in the board's header. Sort and filters open in a dialog so
 * their options do not crowd out results or search errors in a small panel.
 * Active filter chips and the count stay beside the search. Search news
 * stays on its own line, with Details for the full reason.
 *
 * Cards whose own text holds the words show as they are typed; the board
 * search the MCP runs too (DL-531) then adds those it finds in comments,
 * questions and answers, or by meaning (DL-560). "Search by" appears only
 * when the host offers more than words, that is while board embeddings are
 * on.
 *
 * Select values carry a prefix because Radix keeps "" for "nothing chosen",
 * and a declared column or author may be named anything.
 */

import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { More } from "@/components/ui/fold-more";
import { Input } from "@/components/ui/input";
import { RemovableChip } from "@/components/ui/removable-chip";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { TickToggle } from "@/components/ui/tick-toggle";
import type { BoardSearchMode, KanbanColumn } from "@/lib/hylla";
import type { PlainWords } from "@/lib/hylla/boardSearchWords";
import {
  Cancel01Icon,
  FilterHorizontalIcon,
  Search01Icon,
  Sorting05Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactElement,
  type ReactNode,
  type RefObject,
  useId,
  useRef,
  useState,
} from "react";
import { columnLabel } from "./board";
import {
  BOARD_SORTS,
  type BoardFilter,
  filtersOn,
  isFiltered,
  NO_FILTER,
  type ShownSort,
  sortLabel,
} from "./boardView";
import { NOT_YET_RECEIVED } from "./recipients";

const ALL = "all";
const COLUMN = "column:";
const AUTHOR = "author:";

/** A control's height: one touch target, the size every board button has. */
const TALL = "h-(--touch-target)";

/**
 * A control in a narrow panel: its words wrap instead of running past the
 * panel's edge, it is never wider than the row, and it stays at least one
 * touch target tall. A word longer than the row breaks rather than hides.
 */
const WRAPS =
  "h-auto min-h-(--touch-target) max-w-full whitespace-normal text-left [overflow-wrap:anywhere]";

/**
 * A row this narrow gives its words the room an icon and side padding would
 * take, so each word fits a line whole. The words still say what the icon
 * did. Keyed to the finder's own width, since a panel of any size holds it.
 */
const NARROW_ICON = "@max-[10rem]:hidden";
const NARROW_PAD = "@max-[10rem]:px-1.5";

/** A toggle's words: its tick drops above them before a word would break. */
const TOGGLE = `${WRAPS} ${NARROW_PAD} flex-wrap`;

/** The same for a select, whose own height and one-line value are keyed to
 * its `data-size` and its value slot. */
const TALL_SELECT = `${WRAPS} ${NARROW_PAD} shrink-0 @max-[10rem]:gap-0.5 @max-[10rem]:pr-1 data-[size=default]:h-auto data-[size=default]:min-h-(--touch-target) *:data-[slot=select-value]:line-clamp-none`;

/** The words each search mode is offered by. */
export const MODE_LABEL: Readonly<Record<BoardSearchMode, string>> = {
  keyword: "Words",
  vector: "Meaning",
  mixed: "Words and meaning",
};

function isMode(
  value: string,
  modes: readonly BoardSearchMode[],
): value is BoardSearchMode {
  return (modes as readonly string[]).includes(value);
}

/** One filter that is on, as the chip that takes it off. */
interface OnFilter {
  key: string;
  words: string;
  off: Partial<BoardFilter>;
}

/** Every filter under "Filters" that is on, in the order they are offered. */
function onFilters(
  filter: BoardFilter,
  columns: readonly KanbanColumn[],
): OnFilter[] {
  const on: OnFilter[] = [];
  if (filter.column !== null)
    on.push({
      key: "column",
      words: `Column: ${columnLabel(columns, filter.column)}`,
      off: { column: null },
    });
  if (filter.author !== null)
    on.push({
      key: "author",
      words: `Created by: ${filter.author}`,
      off: { author: null },
    });
  if (filter.waiting)
    on.push({
      key: "waiting",
      words: "Waiting on you",
      off: { waiting: false },
    });
  if (filter.files)
    on.push({ key: "files", words: "Has files", off: { files: false } });
  if (filter.unreceived)
    on.push({
      key: "unreceived",
      words: NOT_YET_RECEIVED,
      off: { unreceived: false },
    });
  return on;
}

export function BoardFinder({
  sort,
  onSort,
  filter,
  onFilter,
  columns,
  authors,
  shown,
  total,
  lead,
  onClose,
  mode = "keyword",
  modes = ["keyword"],
  onMode,
  searching = false,
  line = false,
  news = NO_NEWS,
}: {
  /**
   * Keep the line for what a search by meaning has to say, said or not, so
   * nothing below moves when news comes or goes. Set by the person's own
   * choice of mode only.
   */
  line?: boolean;
  /** What the search has to say. A failed search is said even with no line kept. */
  news?: SearchNews;
  /**
   * Drawn first in the field's own row: the board's small name, so the search
   * opened in the board's header row keeps "Board" in view (DL-578 item 1).
   */
  lead?: ReactNode;
  /**
   * Closes the search. Given, the field's one × closes it and Escape in an
   * empty field does too; the field takes focus as it opens.
   */
  onClose?: () => void;
  /** The order shown; "best" only while a search is on. */
  sort: ShownSort;
  onSort: (sort: ShownSort) => void;
  filter: BoardFilter;
  onFilter: (filter: BoardFilter) => void;
  /** The declared columns, in declared order. */
  columns: readonly KanbanColumn[];
  /** Everyone who created a card there is to see. */
  authors: readonly string[];
  shown: number;
  total: number;
  /** How the search box matches. */
  mode?: BoardSearchMode;
  /** The modes the host offers; "Search by" shows only for more than one. */
  modes?: readonly BoardSearchMode[];
  onMode?: (mode: BoardSearchMode) => void;
  /** A search for the box's words is on its way. */
  searching?: boolean;
}): ReactElement {
  const sortId = useId();
  const modeId = useId();
  // "Best match" means nothing without words to match, so it is offered
  // only while the search box holds some.
  const sorts: readonly ShownSort[] =
    filter.text.trim() === "" ? BOARD_SORTS : ["best", ...BOARD_SORTS];
  const on = filtersOn(filter);
  const chips = onFilters(filter, columns);
  const set = (part: Partial<BoardFilter>) => onFilter({ ...filter, ...part });
  const searchBox = useRef<HTMLInputElement>(null);

  return (
    <section
      aria-label="Find cards"
      data-testid="kanban-finder"
      className="@container flex flex-col gap-2"
    >
      <div className="flex flex-wrap items-center gap-2">
        {lead}
        {/* The field and what closes it stay one piece: wrapped apart, the
            close mark would land under the field, beside the sort. Only in a
            panel too narrow for both does the mark take the line under the
            field, at its right: the field keeps room for its own words. */}
        <div className="flex min-w-0 max-w-md flex-[1_1_14rem] flex-wrap items-center justify-end gap-1">
          <div className="relative min-w-[5.25rem] flex-[1_1_5.25rem]">
            <Input
              ref={searchBox}
              type="search"
              // Opened by a tap on the magnifier, which asked to type.
              autoFocus={onClose !== undefined}
              value={filter.text}
              onChange={(e) => set({ text: e.target.value })}
              onKeyDown={(e) => {
                if (e.key !== "Escape") return;
                if (filter.text !== "") {
                  e.preventDefault();
                  e.stopPropagation();
                  set({ text: "" });
                } else if (onClose) {
                  e.preventDefault();
                  e.stopPropagation();
                  onClose();
                }
              }}
              aria-label="Search cards"
              // One short word, so it fits the narrowest panel; the box's name
              // says the rest.
              placeholder="Search"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              data-testid="kanban-search"
              // The browser's own clear mark would sit beside ours. Room is
              // kept for ours only while it shows.
              className={`${TALL} ${onClose === undefined && filter.text !== "" ? "pr-(--touch-target)" : ""} [&::-webkit-search-cancel-button]:hidden`}
            />
            {filter.text !== "" && onClose === undefined && (
              <button
                type="button"
                onClick={() => set({ text: "" })}
                aria-label="Clear search"
                className="absolute top-1/2 right-0 flex size-(--touch-target) -translate-y-1/2 items-center justify-center rounded-full text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
              >
                <HugeiconsIcon icon={Cancel01Icon} size={14} strokeWidth={2} />
              </button>
            )}
          </div>
          {onClose ? (
            // One × only: closing the search also clears what it held, so a
            // second mark to clear the text would be the same thing twice.
            <Button
              variant="ghost"
              size="icon-touch"
              aria-label="Close search"
              data-testid="kanban-search-close"
              onClick={onClose}
            >
              <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
            </Button>
          ) : null}
        </div>
      </div>
      <Dialog>
        <DialogTrigger asChild>
          <Button
            variant="ghost"
            size="touch"
            data-testid="kanban-filters-toggle"
            className={`${WRAPS} justify-self-start self-start`}
          >
            <HugeiconsIcon icon={FilterHorizontalIcon} aria-hidden="true" />
            Sort and filter
            {on > 0 && (
              <Badge variant="secondary" aria-label={`${on} on`}>
                {on}
              </Badge>
            )}
          </Button>
        </DialogTrigger>
        <DialogContent
          aria-modal="true"
          data-testid="kanban-options-dialog"
          className="@container max-h-[calc(100dvh-2rem)] min-w-0 overflow-y-auto [overflow-wrap:anywhere]"
        >
          <DialogHeader className="pr-10">
            <DialogTitle>Sort and filter</DialogTitle>
            <DialogDescription>
              Choose how to search, order and narrow the cards. Changes apply as
              you choose.
            </DialogDescription>
          </DialogHeader>
          <div className="flex min-w-0 flex-col gap-2">
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              {modes.length > 1 && onMode !== undefined && (
                <Select
                  value={mode}
                  onValueChange={(v) => {
                    if (isMode(v, modes)) onMode(v);
                  }}
                >
                  {/* Named by the words it shows, as the sort is. */}
                  <SelectTrigger
                    data-testid="kanban-search-mode"
                    aria-labelledby={modeId}
                    className={TALL_SELECT}
                  >
                    <HugeiconsIcon
                      icon={Search01Icon}
                      aria-hidden="true"
                      className={NARROW_ICON}
                    />
                    <span className="min-w-0">
                      <span id={modeId}>Search by:</span> <SelectValue />
                    </span>
                  </SelectTrigger>
                  <SelectContent>
                    {modes.map((m) => (
                      <SelectItem key={m} value={m}>
                        {MODE_LABEL[m]}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              )}
              <Select
                value={sort}
                onValueChange={(v) => {
                  const chosen = sorts.find((s) => s === v);
                  if (chosen !== undefined) onSort(chosen);
                }}
              >
                {/* Named by the word it shows, so the words seen are the words
              heard; the order chosen is its value. A combobox takes no
              name from its content. */}
                <SelectTrigger
                  data-testid="kanban-sort"
                  aria-labelledby={sortId}
                  className={TALL_SELECT}
                >
                  <HugeiconsIcon
                    icon={Sorting05Icon}
                    aria-hidden="true"
                    className={NARROW_ICON}
                  />
                  <span className="min-w-0">
                    <span id={sortId}>Sort:</span> <SelectValue />
                  </span>
                </SelectTrigger>
                <SelectContent>
                  {sorts.map((s) => (
                    <SelectItem key={s} value={s}>
                      {sortLabel(s)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>

            <fieldset
              data-testid="kanban-filters"
              className="flex min-w-0 flex-wrap items-center gap-2"
            >
              <legend className="sr-only">Filters</legend>
              <Select
                value={filter.column === null ? ALL : COLUMN + filter.column}
                onValueChange={(v) =>
                  set({
                    column: v.startsWith(COLUMN)
                      ? v.slice(COLUMN.length)
                      : null,
                  })
                }
              >
                <SelectTrigger
                  aria-label="Column"
                  data-testid="kanban-filter-column"
                  className={TALL_SELECT}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={ALL}>All columns</SelectItem>
                  {columns.map((c) => (
                    <SelectItem key={c.name} value={COLUMN + c.name}>
                      {columnLabel(columns, c.name)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <Select
                value={filter.author === null ? ALL : AUTHOR + filter.author}
                onValueChange={(v) =>
                  set({
                    author: v.startsWith(AUTHOR)
                      ? v.slice(AUTHOR.length)
                      : null,
                  })
                }
              >
                <SelectTrigger
                  aria-label="Created by"
                  data-testid="kanban-filter-author"
                  className={TALL_SELECT}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={ALL}>Anyone</SelectItem>
                  {authors.map((a) => (
                    <SelectItem key={a} value={AUTHOR + a}>
                      {a}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <TickToggle
                pressed={filter.waiting}
                onPressedChange={(waiting) => set({ waiting })}
                data-testid="kanban-filter-waiting"
                className={TOGGLE}
              >
                Waiting on you
              </TickToggle>
              <TickToggle
                pressed={filter.files}
                onPressedChange={(files) => set({ files })}
                data-testid="kanban-filter-files"
                className={TOGGLE}
              >
                Has files
              </TickToggle>
              <TickToggle
                pressed={filter.unreceived}
                onPressedChange={(unreceived) => set({ unreceived })}
                data-testid="kanban-filter-unreceived"
                className={TOGGLE}
              >
                {NOT_YET_RECEIVED}
              </TickToggle>
            </fieldset>
          </div>
        </DialogContent>
      </Dialog>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        {chips.length > 0 && (
          <ul
            aria-label="Filters on"
            data-testid="kanban-filter-chips"
            className="flex flex-wrap items-center gap-2"
          >
            {chips.map((chip) => (
              <li key={chip.key}>
                <RemovableChip
                  data-filter-chip={chip.key}
                  removeLabel={`Remove filter ${chip.words}`}
                  onRemove={() => set(chip.off)}
                  wrap
                  className={`${NARROW_PAD} @max-[10rem]:gap-1 @max-[10rem]:pr-1`}
                >
                  {chip.words}
                </RemovableChip>
              </li>
            ))}
          </ul>
        )}
        <Count shown={shown} total={total} searching={searching} />
        {isFiltered(filter) && (
          <Button
            variant="ghost"
            size="touch"
            data-testid="kanban-filters-clear"
            className={WRAPS}
            onClick={() => onFilter({ ...NO_FILTER })}
          >
            Clear filters
          </Button>
        )}
      </div>
      {(line || news.searchError !== null) && (
        <SearchLine news={news} searchBox={searchBox} />
      )}
    </section>
  );
}

/**
 * How many cards show, as one status. Every form it can take is laid out in
 * the same place, all but the one said kept invisible, so it is as tall and
 * as wide whichever it says: the words "Searching more…" coming and going
 * never move the board below. In a panel too narrow for the longest form on
 * one line, every form takes the same lines rather than one being cut.
 */
function Count({
  shown,
  total,
  searching,
}: {
  shown: number;
  total: number;
  searching: boolean;
}): ReactElement {
  const counted = `${shown} of ${total} card${total === 1 ? "" : "s"}`;
  // The count is the cards on screen now, never held for the deeper search
  // (DL-560), which only adds to it.
  const busy = `${counted}. Searching more…`;
  const none = `No cards match. ${counted}`;
  const said = searching ? busy : shown === 0 ? none : counted;
  return (
    <div className="grid min-w-0">
      <p
        role="status"
        data-testid="kanban-shown"
        data-empty={shown === 0 ? "" : undefined}
        aria-busy={searching}
        className={`col-start-1 row-start-1 ${
          shown === 0
            ? "text-body text-foreground"
            : "text-body text-muted-foreground"
        }`}
      >
        {said}
      </p>
      {[busy, none]
        .filter((form) => form !== said)
        .map((form) => (
          <span
            key={form}
            aria-hidden="true"
            data-count-form=""
            className="invisible col-start-1 row-start-1 text-body"
          >
            {form}
          </span>
        ))}
    </div>
  );
}

/** What the board's search has to say, for its line. */
export interface SearchNews {
  /** Why the mode chosen is no longer the one searched by. */
  modeNotice: string | null;
  /** Why the last search failed, in the person's words. */
  searchError: PlainWords | null;
  /** Search by meaning is getting ready, in the person's words. */
  gettingReady: string | null;
  /** Search by meaning could not get ready: what to say, and why. */
  meaningFailed: PlainWords | null;
  /** Asks the host to try again to get search by meaning ready. */
  onRetryMeaning?: () => void;
}

const NO_NEWS: SearchNews = {
  modeNotice: null,
  searchError: null,
  gettingReady: null,
  meaningFailed: null,
};

/**
 * The line's words. Short, so in the app's own font each is whole on one line
 * in the narrowest finder; Details says the rest.
 */
export const LINE_WORDS = {
  gettingReady: "Getting ready…",
  meaningFailed: "Not ready.",
  searchFailed: "Search failed.",
  meaningOff: "Meaning off.",
} as const;

/**
 * Everything the line can say. Each is laid out, unseen, where the line says
 * it, so the line is as tall as its tallest news in the person's own font and
 * width, and holds that height whatever it says now.
 */
const LINE_FORMS = [
  { words: LINE_WORDS.gettingReady, failure: false, details: false },
  { words: LINE_WORDS.meaningOff, failure: false, details: true },
  { words: LINE_WORDS.meaningFailed, failure: true, details: true },
  { words: LINE_WORDS.searchFailed, failure: true, details: true },
] as const;

/**
 * One form of the line. Words too wide for the line, in a wide font, break
 * between words; Details drops under them when the two do not fit side by
 * side.
 */
const LINE_ROW =
  "col-start-1 row-start-1 flex min-w-0 flex-wrap content-start items-center gap-x-1 *:min-h-(--touch-target)";

const DETAILS_LOOK = `${buttonVariants({ variant: "outline", size: "touch" })} ${NARROW_PAD}`;

/**
 * One line, always the same height, saying what the search has to say: that
 * meaning is getting ready, that it is off, or that a search failed, with
 * Details beside the last two. It takes its place only when the person
 * chooses to search by meaning, never when news comes, so no card below ever
 * moves for it. Details opens the rest, the reason, the host's own words and
 * Try again where it applies, in a dialog the person opens, which gives focus
 * back to Details when closed.
 */
function SearchLine({
  news,
  searchBox,
}: {
  news: SearchNews;
  /** Where focus goes once the dialog closes with Details gone. */
  searchBox: RefObject<HTMLInputElement | null>;
}): ReactElement {
  const [open, setOpen] = useState(false);
  const details = useRef<HTMLButtonElement>(null);
  const failure =
    news.meaningFailed !== null
      ? {
          title: "Search by meaning is not ready",
          line: LINE_WORDS.meaningFailed,
          testId: "kanban-search-meaning-failed",
          words: news.meaningFailed,
          retry: news.onRetryMeaning,
        }
      : news.searchError !== null
        ? {
            title: "The search failed",
            line: LINE_WORDS.searchFailed,
            testId: "kanban-search-error",
            words: news.searchError,
            retry: undefined,
          }
        : null;
  const ready = failure === null ? news.gettingReady : null;
  const off = failure === null && ready === null ? news.modeNotice : null;
  const told =
    failure ??
    (off === null
      ? null
      : {
          title: "Search by meaning is off",
          words: { said: off, detail: null },
          retry: undefined,
        });
  const said: PlainWords | null = told?.words ?? null;
  const detailsButton = (
    <Button
      ref={details}
      variant="outline"
      size="touch"
      aria-haspopup="dialog"
      data-testid="kanban-search-details-open"
      className={NARROW_PAD}
      onClick={() => setOpen(true)}
    >
      Details
    </Button>
  );
  return (
    <div
      data-testid="kanban-search-line"
      data-news={told !== null || ready !== null ? "" : undefined}
      // Every form in one cell: the line is as tall as the tallest, whatever
      // it says or not, at any font and width.
      className="relative grid min-w-0 grid-cols-1 text-body"
    >
      {LINE_FORMS.map((form) => (
        <div
          key={form.words}
          aria-hidden="true"
          data-line-form=""
          className={`invisible ${LINE_ROW}`}
        >
          <span
            className={`flex items-center ${form.failure ? "font-bold" : ""}`}
          >
            {form.words}
          </span>
          {form.details && <span className={DETAILS_LOOK}>Details</span>}
        </div>
      ))}
      <div className={LINE_ROW}>
        {/* Always there while the line is: a live region inserted with its
            text is not announced. Empty, it is out of the flow, so it takes
            no row of its own and what follows starts at the line's edge. */}
        <p
          role="status"
          data-testid="kanban-search-status"
          className={`flex items-center empty:absolute ${ready !== null ? "text-muted-foreground" : ""}`}
        >
          {ready !== null
            ? LINE_WORDS.gettingReady
            : off !== null
              ? LINE_WORDS.meaningOff
              : ""}
        </p>
        {failure !== null && (
          // Inserted with its words, so a new failure is announced, once.
          <p
            key={failure.testId}
            role="alert"
            data-tone="error"
            data-testid={failure.testId}
            className="flex items-center font-bold"
          >
            {failure.line}
          </p>
        )}
        {told !== null && detailsButton}
      </div>
      <Dialog open={open && told !== null} onOpenChange={setOpen}>
        <DialogContent
          data-testid="kanban-search-details"
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            (details.current?.isConnected
              ? details.current
              : searchBox.current
            )?.focus();
          }}
        >
          {told !== null && said !== null && (
            <>
              <DialogHeader>
                <DialogTitle>{told.title}</DialogTitle>
                <DialogDescription className="text-foreground">
                  {said.said}
                </DialogDescription>
              </DialogHeader>
              {said.why != null && (
                <p data-testid="kanban-search-details-why">{`Why: ${said.why}`}</p>
              )}
              {said.detail !== null && (
                // The host's own words, for whoever needs them.
                <div className="w-full min-w-0">
                  <More title="More">{said.detail}</More>
                </div>
              )}
              {told.retry !== undefined && (
                <Button
                  variant="outline"
                  size="touch"
                  data-testid="kanban-search-meaning-retry"
                  className={`${WRAPS} justify-self-start`}
                  onClick={() => {
                    setOpen(false);
                    told.retry?.();
                  }}
                >
                  Try again
                </Button>
              )}
            </>
          )}
        </DialogContent>
      </Dialog>
    </div>
  );
}
