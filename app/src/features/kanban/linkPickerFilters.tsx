/**
 * The `[[` picker's filters for its card lists: one Filters button beside
 * the search field opens one row under it, with the board's columns and
 * "Archived too". They start off each time the picker opens, since its
 * state is the picker's own.
 */

import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import type {
  HyllaClient,
  KanbanColumn,
  LinkCandidatesRequest,
} from "@/lib/hylla";
import { FilterHorizontalIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type CSSProperties,
  type KeyboardEvent,
  type ReactElement,
  type SyntheticEvent,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { columnLabel } from "./board";
import { wordsOf } from "./LinkLineChooser";

/** What the filters add to a page asked for. */
type FilterRequest = Pick<LinkCandidatesRequest, "in_column" | "archived">;

export interface LinkPickerFilters {
  /** Added to every page asked; empty where the filters do not apply. */
  request: FilterRequest;
  /** Part of the list's key: a page of other filters is another list. */
  key: string;
  /** The Filters button, or `null` where the filters do not apply. */
  button: ReactElement | null;
  /** The open row, or `null`. */
  row: ReactElement | null;
  /** The list's room: the open row takes one row of it. */
  listStyle: (listMax: number | null) => CSSProperties | undefined;
}

type Columns =
  | { kind: "unread" }
  | { kind: "reading" }
  | { kind: "read"; columns: KanbanColumn[] }
  | { kind: "failed"; words: string };

const ALL = "all";
const COLUMN = "column:";

/** The look the picker's other focus rings use. */
const RING = "focus-visible:outline-2 focus-visible:outline-ring";

/**
 * cmdk's root takes the arrow keys, Home, End and Return for its rows, from
 * anything inside it. The row's controls keep them; Escape still closes the
 * picker, as from anywhere in it.
 */
function keepKeys(e: KeyboardEvent): void {
  if (e.key !== "Escape") e.stopPropagation();
}

/**
 * The column list's options are drawn apart but are the row's in React: none
 * of their keys or touches reaches the picker, so Escape closes the list
 * alone and a swipe in it moves no tab.
 */
function keepAll(e: SyntheticEvent): void {
  e.stopPropagation();
}

/** Says a card in the list is archived, in words, never colour alone. */
export function ArchivedMark(): ReactElement {
  return (
    <span className="rounded-sm border px-1 text-small text-muted-foreground">
      Archived
    </span>
  );
}

/**
 * The filters of one picker. `applies` is true in the Card tab and in the
 * Comment tab's card step; `onChange` asks the first page again.
 */
export function useLinkPickerFilters({
  client,
  phone,
  applies,
  onChange,
}: {
  client: HyllaClient;
  phone: boolean;
  applies: boolean;
  onChange: () => void;
}): LinkPickerFilters {
  const rowId = useId();
  const [column, setColumn] = useState<string | null>(null);
  const [archived, setArchived] = useState(false);
  const [open, setOpen] = useState(false);
  // Opened by a key, focus goes into the row; by a press, it stays in the
  // search field, so typing goes on.
  const [byKey, setByKey] = useState(false);
  const [columns, setColumns] = useState<Columns>({ kind: "unread" });
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  // Read when the row first opens: most picks never open it, and each read
  // goes over the link on the phone.
  const readColumns = (): void => {
    if (columns.kind !== "unread") return;
    setColumns({ kind: "reading" });
    client.boardColumns().then(
      (read) => live.current && setColumns({ kind: "read", columns: read }),
      (e: unknown) =>
        live.current && setColumns({ kind: "failed", words: wordsOf(e) }),
    );
  };
  const request = useMemo<FilterRequest>(
    () =>
      applies
        ? {
            ...(column === null ? {} : { in_column: column }),
            ...(archived ? { archived: true } : {}),
          }
        : {},
    [applies, column, archived],
  );
  const on = column !== null || archived;
  const shown = applies && open;

  const button = applies ? (
    <Button
      type="button"
      variant={open ? "secondary" : "ghost"}
      size={phone ? "touch" : "sm"}
      aria-label={on ? "Filters, on" : "Filters"}
      aria-expanded={open}
      aria-controls={open ? rowId : undefined}
      onMouseDown={(e) => e.preventDefault()}
      onKeyDown={keepKeys}
      onClick={(e) => {
        setByKey(e.detail === 0);
        setOpen((was) => !was);
        readColumns();
      }}
      className={`relative shrink-0 ${RING}`}
    >
      <HugeiconsIcon icon={FilterHorizontalIcon} aria-hidden="true" />
      Filters
      {on && (
        <span
          aria-hidden="true"
          data-filters-on=""
          className="absolute top-1 right-1 size-2 rounded-full bg-primary"
        />
      )}
    </Button>
  ) : null;

  const row = shown ? (
    <FiltersRow
      id={rowId}
      phone={phone}
      focusFirst={byKey}
      columns={columns}
      column={column}
      archived={archived}
      onColumn={(next) => {
        if (next === column) return;
        onChange();
        setColumn(next);
      }}
      onArchived={(next) => {
        onChange();
        setArchived(next);
      }}
    />
  ) : null;

  const listStyle = (listMax: number | null): CSSProperties | undefined => {
    if (listMax === null) return undefined;
    const room = `min(18rem, ${listMax}px)`;
    if (!shown) return { maxHeight: room };
    // The row is one control tall with `py-1` around it.
    const rowRoom = phone ? "var(--touch-target) - 0.5rem" : "2.5rem";
    return { maxHeight: `calc(${room} - ${rowRoom})` };
  };

  return {
    request,
    key: applies ? `|${column ?? ""}|${archived ? "archived" : ""}` : "",
    button,
    row,
    listStyle,
  };
}

function FiltersRow({
  id,
  phone,
  focusFirst,
  columns,
  column,
  archived,
  onColumn,
  onArchived,
}: {
  id: string;
  phone: boolean;
  focusFirst: boolean;
  columns: Columns;
  column: string | null;
  archived: boolean;
  onColumn: (column: string | null) => void;
  onArchived: (archived: boolean) => void;
}): ReactElement {
  const switchId = useId();
  const first = useRef<HTMLButtonElement | null>(null);
  // In the commit that draws the row, so a key pressed next lands in it.
  // biome-ignore lint/correctness/useExhaustiveDependencies: only as the row opens.
  useLayoutEffect(() => {
    if (focusFirst) first.current?.focus();
  }, []);
  const declared = columns.kind === "read" ? columns.columns : [];
  return (
    <fieldset
      data-link-filters=""
      id={id}
      onKeyDown={keepKeys}
      className="flex min-w-0 items-center gap-3 px-2 py-1"
    >
      <legend className="sr-only">Filters</legend>
      <Select
        value={column === null ? ALL : COLUMN + column}
        onValueChange={(v) =>
          onColumn(v.startsWith(COLUMN) ? v.slice(COLUMN.length) : null)
        }
      >
        <SelectTrigger
          ref={first}
          aria-label="Column"
          size={phone ? "default" : "sm"}
          className={`min-w-0 ${phone ? "data-[size=default]:h-(--touch-target)" : ""}`}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent
          onKeyDown={keepAll}
          onTouchStart={keepAll}
          onTouchEnd={keepAll}
        >
          <SelectItem value={ALL}>All columns</SelectItem>
          {declared.map((c) => (
            <SelectItem key={c.name} value={COLUMN + c.name}>
              {columnLabel(declared, c.name)}
            </SelectItem>
          ))}
          {columns.kind === "reading" && (
            <SelectItem value="reading" disabled>
              Reading the columns…
            </SelectItem>
          )}
          {columns.kind === "failed" && (
            <SelectItem value="failed" disabled>
              {`The columns could not be read: ${columns.words}`}
            </SelectItem>
          )}
        </SelectContent>
      </Select>
      <label
        htmlFor={switchId}
        className={`flex shrink-0 items-center gap-2 text-label ${phone ? "min-h-(--touch-target)" : "min-h-8"}`}
      >
        <Switch id={switchId} checked={archived} onCheckedChange={onArchived} />
        Archived too
      </label>
    </fieldset>
  );
}
