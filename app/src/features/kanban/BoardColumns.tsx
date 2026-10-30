/**
 * The person's own columns (DL-531 items 2-3, DL-568 item 2): show or hide
 * each, move it left or right, rename it, add one, show the Archived lane,
 * and show sub-cards as their own cards (DL-665 item 2). One list on every
 * device, each change sent to the desktop as it is made, so nothing waits on
 * a Save.
 *
 * Order is changed with buttons, not by dragging: a button works the same by
 * keyboard, screen reader, finger and mouse.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import type {
  BoardColumnRequest,
  HyllaClient,
  KanbanColumn,
} from "@/lib/hylla";
import ArrowDown01Icon from "@hugeicons/core-free-icons/ArrowDown01Icon";
import ArrowUp01Icon from "@hugeicons/core-free-icons/ArrowUp01Icon";
import PencilEdit02Icon from "@hugeicons/core-free-icons/PencilEdit02Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { type ReactElement, useId, useState } from "react";
import { columnLabel } from "./board";
import { refusalReason } from "./KanbanCardDetail";
import { WritesOffNote } from "./WritesOff";

/**
 * The id a new column is stored by, made from the words the person typed:
 * lowercase letters and digits, runs of anything else one `_`, accents off.
 * Empty when the words hold no letter or digit.
 */
export function columnId(words: string): string {
  return words
    .normalize("NFD")
    .replace(/\p{M}+/gu, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, "_")
    .replace(/^_+|_+$/g, "");
}

/** The columns in the order the board shows them. */
function inOrder(columns: readonly KanbanColumn[]): KanbanColumn[] {
  return [...columns].sort((a, b) => a.position - b.position);
}

function message(e: unknown): string {
  return refusalReason(e instanceof Error ? e.message : String(e));
}

/** One column's row: show, move, rename. */
function ColumnRow({
  column,
  label,
  first,
  last,
  busy,
  off,
  onChange,
  onMove,
  renaming,
  onRename,
}: {
  column: KanbanColumn;
  label: string;
  first: boolean;
  last: boolean;
  busy: boolean;
  /** The id of what says why changes are off, while they are. */
  off: string | null;
  onChange: (request: BoardColumnRequest) => void;
  onMove: (by: -1 | 1) => void;
  renaming: boolean;
  onRename: (open: boolean) => void;
}): ReactElement {
  const [words, setWords] = useState(label);
  const boxId = useId();
  const showId = useId();
  const shown = column.hidden !== true;
  const stopped = busy || off !== null;
  const why = off ?? undefined;
  return (
    <li data-column-row={column.name} className="flex flex-col gap-1">
      <div className="flex min-h-(--touch-target) items-center gap-2">
        {/* The name is part of the box's target: a finger aims at the words. */}
        <label
          htmlFor={showId}
          className={`flex min-h-(--touch-target) min-w-0 flex-1 items-center gap-2 pl-1 ${off === null ? "cursor-pointer" : "cursor-not-allowed"}`}
        >
          <Checkbox
            id={showId}
            checked={shown}
            disabled={stopped}
            aria-describedby={why}
            aria-label={`Show ${label}`}
            onCheckedChange={(on) =>
              onChange({ op: "hide", name: column.name, hidden: on !== true })
            }
          />
          <span
            data-column-row-label=""
            className={`min-w-0 flex-1 break-words text-body ${shown ? "" : "text-muted-foreground"}`}
          >
            {label}
          </span>
          {!shown && (
            <span className="text-small text-muted-foreground">Hidden</span>
          )}
        </label>
        <Button
          type="button"
          variant="ghost"
          size="icon-touch"
          disabled={stopped || first}
          aria-describedby={why}
          aria-label={`Move ${label} up`}
          onClick={() => onMove(-1)}
        >
          <HugeiconsIcon icon={ArrowUp01Icon} aria-hidden="true" />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-touch"
          disabled={stopped || last}
          aria-describedby={why}
          aria-label={`Move ${label} down`}
          onClick={() => onMove(1)}
        >
          <HugeiconsIcon icon={ArrowDown01Icon} aria-hidden="true" />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-touch"
          disabled={stopped}
          aria-describedby={why}
          aria-label={`Rename ${label}`}
          aria-expanded={renaming}
          onClick={() => {
            setWords(label);
            onRename(!renaming);
          }}
        >
          <HugeiconsIcon icon={PencilEdit02Icon} aria-hidden="true" />
        </Button>
      </div>
      {renaming && (
        <form
          className="flex items-center gap-2 pl-7"
          onSubmit={(e) => {
            e.preventDefault();
            const next = words.trim();
            onChange({
              op: "rename",
              name: column.name,
              label: next === "" ? null : next,
            });
            onRename(false);
          }}
        >
          <label htmlFor={boxId} className="sr-only">
            New name
          </label>
          <Input
            id={boxId}
            autoFocus
            value={words}
            onChange={(e) => setWords(e.target.value)}
            className="min-w-0 flex-1"
          />
          <Button
            type="submit"
            size="touch"
            disabled={stopped}
            aria-describedby={why}
          >
            Save name
          </Button>
        </form>
      )}
    </li>
  );
}

/**
 * The Columns list. `onChanged` is told after each change the desktop takes,
 * so the board reads itself again.
 */
export function BoardColumns({
  client,
  columns,
  archivedShown,
  archivedCount,
  subCardsSeparate = false,
  writesOff = null,
  open,
  onOpenChange,
  returnFocus,
  onChanged,
}: {
  client: HyllaClient;
  columns: readonly KanbanColumn[];
  archivedShown: boolean;
  archivedCount: number;
  /** Whether sub-cards show as their own cards, as the board read says. */
  subCardsSeparate?: boolean;
  /**
   * Why changes are off, while they are. Every change here is saved on the
   * desktop, so with no way to reach it each control is off and points at
   * this line, said inside the dialog since the modal hides the board's.
   */
  writesOff?: string | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /**
   * Where focus goes when the list closes. The list is opened from outside,
   * with no dialog trigger, so without this focus would fall to the page.
   */
  returnFocus: () => HTMLElement | null;
  onChanged: () => void;
}): ReactElement {
  // The desktop's answer, until the board's next read brings the same.
  const [answered, setAnswered] = useState<KanbanColumn[] | null>(null);
  const [laneShown, setLaneShown] = useState<boolean | null>(null);
  const [separateShown, setSeparateShown] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [newWords, setNewWords] = useState("");
  const newId = useId();
  const laneId = useId();
  const subId = useId();
  const subHintId = useId();
  const offId = useId();
  const off = writesOff === null ? null : offId;
  const list = inOrder(answered ?? columns);
  const lane = laneShown ?? archivedShown;
  const separate = separateShown ?? subCardsSeparate;
  const label = (c: KanbanColumn) => columnLabel(list, c.name);

  const send = async (act: () => Promise<void>): Promise<void> => {
    setBusy(true);
    setFailure(null);
    try {
      await act();
      onChanged();
    } catch (e) {
      setFailure(message(e));
    } finally {
      setBusy(false);
    }
  };
  const change = (request: BoardColumnRequest) =>
    void send(async () => {
      setAnswered(await client.boardColumnChange(request));
    });
  const move = (index: number, by: -1 | 1) => {
    const names = list.map((c) => c.name);
    const [name] = names.splice(index, 1);
    names.splice(index + by, 0, name);
    change({ op: "reorder", names });
  };
  const add = () => {
    const words = newWords.trim();
    const name = columnId(words);
    if (name === "") {
      setFailure("A column's name needs a letter or a digit.");
      return;
    }
    void send(async () => {
      setAnswered(
        await client.boardColumnChange({ op: "add", name, label: words }),
      );
      setNewWords("");
    });
  };
  const noneShown = list.every((c) => c.hidden === true);

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) {
          setAnswered(null);
          setLaneShown(null);
          setSeparateShown(null);
          setFailure(null);
          setRenaming(null);
        }
        onOpenChange(next);
      }}
    >
      <DialogContent
        data-testid="kanban-columns"
        onCloseAutoFocus={(e) => {
          const to = returnFocus();
          if (to === null) return;
          e.preventDefault();
          to.focus();
        }}
        className="flex max-h-[92vh] flex-col overflow-hidden max-sm:max-w-[calc(100%-1rem)] max-sm:px-3"
      >
        <DialogHeader className="shrink-0 pr-10">
          <DialogTitle>Columns</DialogTitle>
          <DialogDescription>
            Tick a column to show it. The arrows move it.
            <br />
            To move a card, drag it, or press and hold it on a touch screen.
            With a keyboard, press Alt and an arrow key.
          </DialogDescription>
        </DialogHeader>
        <div className="flex min-h-0 flex-col gap-3 overflow-y-auto">
          {writesOff !== null && <WritesOffNote id={offId} text={writesOff} />}
          {failure !== null && (
            <Alert variant="destructive" data-tone="error">
              <AlertTitle>Column not changed</AlertTitle>
              <AlertDescription>{failure}</AlertDescription>
            </Alert>
          )}
          {noneShown && (
            <p className="text-body text-muted-foreground" role="status">
              No column is shown.
              <br />
              The board is empty until you tick one.
            </p>
          )}
          <ul aria-label="Board columns" className="flex flex-col gap-1">
            {list.map((c, i) => (
              <ColumnRow
                key={c.name}
                column={c}
                label={label(c)}
                first={i === 0}
                last={i === list.length - 1}
                busy={busy}
                off={off}
                onChange={change}
                onMove={(by) => move(i, by)}
                renaming={renaming === c.name}
                onRename={(on) => setRenaming(on ? c.name : null)}
              />
            ))}
            <li className="flex min-h-(--touch-target) items-center gap-2 border-t pt-1">
              <label
                htmlFor={laneId}
                className={`flex min-h-(--touch-target) min-w-0 flex-1 items-center gap-2 pl-1 ${off === null ? "cursor-pointer" : "cursor-not-allowed"}`}
              >
                <Checkbox
                  id={laneId}
                  checked={lane}
                  disabled={busy || off !== null}
                  aria-describedby={off ?? undefined}
                  aria-label={`Show Archived (${archivedCount} card${archivedCount === 1 ? "" : "s"})`}
                  onCheckedChange={(on) =>
                    void send(async () => {
                      const next = await client.boardArchivedLaneSet(
                        on === true,
                      );
                      setLaneShown(next.shown);
                    })
                  }
                />
                <span
                  data-archived-label=""
                  className="min-w-0 flex-1 text-body"
                >
                  Archived
                  <span className="text-muted-foreground">
                    {" "}
                    · {archivedCount} card{archivedCount === 1 ? "" : "s"}
                  </span>
                </span>
              </label>
            </li>
            <li className="flex min-h-(--touch-target) items-center gap-2">
              <label
                htmlFor={subId}
                className={`flex min-h-(--touch-target) min-w-0 flex-1 items-center gap-2 pl-1 ${off === null ? "cursor-pointer" : "cursor-not-allowed"}`}
              >
                <Checkbox
                  id={subId}
                  checked={separate}
                  disabled={busy || off !== null}
                  aria-describedby={
                    off === null ? subHintId : `${off} ${subHintId}`
                  }
                  aria-label="Sub-cards as their own cards"
                  data-testid="kanban-sub-cards-separate"
                  onCheckedChange={(on) =>
                    void send(async () => {
                      const next = await client.boardSubCardsSet(on === true);
                      setSeparateShown(next.separate);
                    })
                  }
                />
                <span className="min-w-0 flex-1 text-body">
                  Sub-cards as their own cards
                  <span
                    id={subHintId}
                    className="block text-small text-muted-foreground"
                  >
                    Off: a sub-card shows inside its parent.
                  </span>
                </span>
              </label>
            </li>
          </ul>
          <form
            className="flex flex-wrap items-center gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              add();
            }}
          >
            <label htmlFor={newId} className="sr-only">
              New column
            </label>
            <Input
              id={newId}
              value={newWords}
              placeholder="New column"
              disabled={off !== null}
              aria-describedby={off ?? undefined}
              onChange={(e) => setNewWords(e.target.value)}
              className="min-w-0 flex-[1_1_10rem]"
            />
            <Button
              type="submit"
              size="touch"
              disabled={busy || off !== null}
              aria-describedby={off ?? undefined}
            >
              Add column
            </Button>
          </form>
        </div>
      </DialogContent>
    </Dialog>
  );
}
