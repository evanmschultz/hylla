/**
 * Search, sort and filters for the board. Search and sort are always in
 * view; the filters open on request, so the board leads on a phone. The count
 * says how many cards show, and Clear puts every card back.
 *
 * Select values carry a prefix because Radix keeps "" for "nothing chosen",
 * and a declared column or author may be named anything.
 */

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Toggle } from "@/components/ui/toggle";
import type { KanbanColumn } from "@/lib/hylla";
import { Cancel01Icon, Tick02Icon } from "@hugeicons/core-free-icons";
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

const ALL = "all";
const COLUMN = "column:";
const AUTHOR = "author:";

/** A control's height: one touch target, the size every board button has. */
const TALL = "h-(--touch-target)";

/** The same for a select, whose own height is keyed to its `data-size`. */
const TALL_SELECT = "data-[size=default]:h-(--touch-target)";

function FilterToggle({
  pressed,
  onPressedChange,
  testId,
  children,
}: {
  pressed: boolean;
  onPressedChange: (on: boolean) => void;
  testId: string;
  children: ReactNode;
}): ReactElement {
  return (
    <Toggle
      variant="outline"
      pressed={pressed}
      onPressedChange={onPressedChange}
      data-testid={testId}
      // Pressed shows by a tick and a border too, never by shade alone.
      className={`${TALL} aria-pressed:border-primary`}
    >
      {pressed && <HugeiconsIcon icon={Tick02Icon} size={14} aria-hidden />}
      {children}
    </Toggle>
  );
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
}: {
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
  const on = filtersOn(filter);
  const set = (part: Partial<BoardFilter>) => onFilter({ ...filter, ...part });

  return (
    <section
      aria-label="Find cards"
      data-testid="kanban-finder"
      className="flex flex-col gap-2"
    >
      <div className="flex flex-wrap items-center gap-2">
        <div className="relative min-w-0 max-w-md flex-[1_1_14rem]">
          <Input
            type="search"
            value={filter.text}
            onChange={(e) => set({ text: e.target.value })}
            onKeyDown={(e) => {
              if (e.key === "Escape" && filter.text !== "") {
                e.preventDefault();
                e.stopPropagation();
                set({ text: "" });
              }
            }}
            aria-label="Search cards"
            placeholder="Search cards"
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
            data-testid="kanban-search"
            // The browser's own clear mark would sit beside ours.
            className={`${TALL} pr-(--touch-target) [&::-webkit-search-cancel-button]:hidden`}
          />
          {filter.text !== "" && (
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
        <Select
          value={sort}
          onValueChange={(v) => {
            if (isBoardSort(v)) onSort(v);
          }}
        >
          <SelectTrigger
            aria-label="Sort cards"
            data-testid="kanban-sort"
            className={TALL_SELECT}
          >
            <SelectValue />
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
        >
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
        <FilterToggle
          pressed={filter.waiting}
          onPressedChange={(waiting) => set({ waiting })}
          testId="kanban-filter-waiting"
        >
          Waiting on you
        </FilterToggle>
        <FilterToggle
          pressed={filter.files}
          onPressedChange={(files) => set({ files })}
          testId="kanban-filter-files"
        >
          Has files
        </FilterToggle>
      </fieldset>

      <div className="flex flex-wrap items-center gap-x-3">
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
