/**
 * The board's search, sort and filters alone, in a panel of a given width,
 * for a spec to measure in a real browser. The live board shows "Search by"
 * only while board embeddings are on, and the devserver ships them off, so
 * this mounts the same component with every mode offered. Everything drawn
 * and every choice made is the component's own.
 *
 * Served by Vite as source, as `compose.tsx` is.
 */
import { BoardFinder } from "@/features/kanban/BoardFinder";
import type { BoardFilter, ShownSort } from "@/features/kanban/boardView";
import type { BoardSearchMode, KanbanColumn } from "@/lib/hylla";
import type { PlainWords } from "@/lib/hylla/boardSearchWords";
import { useState } from "react";
import { createRoot } from "react-dom/client";

const COLUMNS: KanbanColumn[] = [
  { name: "backlog", label: "Backlog", position: 0 },
  { name: "running", label: "Running", position: 1 },
  { name: "waiting-on-review", label: "Waiting on review", position: 2 },
];

export interface FinderMount {
  /** The panel's width in CSS px. */
  width: number;
  filter: BoardFilter;
  sort: ShownSort;
  mode: BoardSearchMode;
  error: PlainWords | null;
  /** Why the mode chosen is no longer the one searched by. */
  notice?: string | null;
  /** Search by meaning is getting ready. */
  gettingReady?: string | null;
}

function Finder({ start }: { start: FinderMount }) {
  const [filter, setFilter] = useState(start.filter);
  const [sort, setSort] = useState(start.sort);
  const [mode, setMode] = useState(start.mode);
  return (
    <BoardFinder
      sort={sort}
      onSort={setSort}
      filter={filter}
      onFilter={setFilter}
      columns={COLUMNS}
      authors={["orchestrator", "evan"]}
      shown={3}
      total={300}
      mode={mode}
      modes={["keyword", "vector", "mixed"]}
      onMode={setMode}
      searchError={start.error}
      modeNotice={start.notice ?? null}
      gettingReady={start.gettingReady ?? null}
    />
  );
}

export function mountBoardFinder(start: FinderMount): void {
  const host = document.createElement("div");
  host.setAttribute("data-testid", "finder-panel");
  // The board's own side gutter (`px-4`), at the panel's width.
  Object.assign(host.style, {
    position: "fixed",
    top: "0",
    left: "0",
    zIndex: "40",
    width: `${start.width}px`,
    boxSizing: "border-box",
    padding: "8px 16px",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(<Finder start={start} />);
}
