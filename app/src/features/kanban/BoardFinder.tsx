/**
 * Search, sort and filters for the board (DL-517). They sit under the
 * board's heading and stay in view while the board scrolls under them. Each
 * says what it does: "Sort: <order>", and a Filters button that looks pressed
 * while its filters are open. Every filter that is on shows as a chip that
 * takes it off again, so what narrows the board is always on screen. The
 * count says how many cards show.
 *
 * Select values carry a prefix because Radix keeps "" for "nothing chosen",
 * and a declared column or author may be named anything.
 */

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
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
import type { KanbanColumn } from "@/lib/hylla";
import {
  Cancel01Icon,
  FilterHorizontalIcon,
  Sorting05Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { type ReactElement, type ReactNode, useId, useState } from "react";
import { columnLabel } from "./board";
import {
  BOARD_SORTS,
  type BoardFilter,
  type BoardSort,
  filtersOn,
  isBoardSort,
  isFiltered,
  NO_FILTER,
  SORT_LABEL,
} from "./boardView";
import { NOT_YET_RECEIVED } from "./recipients";

const ALL = "all";
const COLUMN = "column:";
const AUTHOR = "author:";

/** A control's height: one touch target, the size every board button has. */
const TALL = "h-(--touch-target)";

/** The same for a select, whose own height is keyed to its `data-size`. */
const TALL_SELECT = "data-[size=default]:h-(--touch-target)";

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
}: {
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
  sort: BoardSort;
  onSort: (sort: BoardSort) => void;
  filter: BoardFilter;
  onFilter: (filter: BoardFilter) => void;
  /** The declared columns, in declared order. */
  columns: readonly KanbanColumn[];
  /** Everyone who created a card there is to see. */
  authors: readonly string[];
  shown: number;
  total: number;
}): ReactElement {
  const [open, setOpen] = useState(false);
  const filtersId = useId();
  const sortId = useId();
  const on = filtersOn(filter);
  const chips = onFilters(filter, columns);
  const set = (part: Partial<BoardFilter>) => onFilter({ ...filter, ...part });

  return (
    <section
      aria-label="Find cards"
      data-testid="kanban-finder"
      className="flex flex-col gap-2"
    >
      <div className="flex flex-wrap items-center gap-2">
        {lead}
        {/* The field and what closes it stay one piece: wrapped apart, the
            close mark would land under the field, beside the sort. */}
        <div className="flex min-w-0 max-w-md flex-[1_1_14rem] items-center gap-1">
          <div className="relative min-w-0 flex-1">
            <Input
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
              placeholder="Search cards"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              data-testid="kanban-search"
              // The browser's own clear mark would sit beside ours.
              className={`${TALL} ${onClose ? "" : "pr-(--touch-target)"} [&::-webkit-search-cancel-button]:hidden`}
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
        <Select
          value={sort}
          onValueChange={(v) => {
            if (isBoardSort(v)) onSort(v);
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
            <HugeiconsIcon icon={Sorting05Icon} aria-hidden="true" />
            <span className="truncate">
              <span id={sortId}>Sort:</span> <SelectValue />
            </span>
          </SelectTrigger>
          <SelectContent>
            {BOARD_SORTS.map((s) => (
              <SelectItem key={s} value={s}>
                {SORT_LABEL[s]}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Button
          variant="outline"
          size="touch"
          aria-expanded={open}
          aria-controls={filtersId}
          data-testid="kanban-filters-toggle"
          onClick={() => setOpen((v) => !v)}
          // Pressed while open: filled and bordered, never by shade alone.
          className="aria-expanded:border-primary aria-expanded:bg-accent aria-expanded:text-accent-foreground"
        >
          <HugeiconsIcon icon={FilterHorizontalIcon} aria-hidden="true" />
          Filters
          {on > 0 && (
            <Badge variant="secondary" aria-label={`${on} on`}>
              {on}
            </Badge>
          )}
        </Button>
      </div>

      <fieldset
        id={filtersId}
        hidden={!open}
        data-testid="kanban-filters"
        className="flex min-w-0 flex-wrap items-center gap-2"
      >
        <legend className="sr-only">Filters</legend>
        <Select
          value={filter.column === null ? ALL : COLUMN + filter.column}
          onValueChange={(v) =>
            set({
              column: v.startsWith(COLUMN) ? v.slice(COLUMN.length) : null,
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
              author: v.startsWith(AUTHOR) ? v.slice(AUTHOR.length) : null,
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
        >
          Waiting on you
        </TickToggle>
        <TickToggle
          pressed={filter.files}
          onPressedChange={(files) => set({ files })}
          data-testid="kanban-filter-files"
        >
          Has files
        </TickToggle>
        <TickToggle
          pressed={filter.unreceived}
          onPressedChange={(unreceived) => set({ unreceived })}
          data-testid="kanban-filter-unreceived"
        >
          {NOT_YET_RECEIVED}
        </TickToggle>
      </fieldset>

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
                >
                  {chip.words}
                </RemovableChip>
              </li>
            ))}
          </ul>
        )}
        <p
          role="status"
          data-testid="kanban-shown"
          data-empty={shown === 0 ? "" : undefined}
          className={
            shown === 0
              ? "text-sm font-medium text-foreground"
              : "text-sm text-muted-foreground"
          }
        >
          {shown === 0 && "No cards match. "}
          {shown} of {total} card{total === 1 ? "" : "s"}
        </p>
        {isFiltered(filter) && (
          <Button
            variant="ghost"
            size="touch"
            data-testid="kanban-filters-clear"
            onClick={() => onFilter({ ...NO_FILTER })}
          >
            Clear filters
          </Button>
        )}
      </div>
    </section>
  );
}
