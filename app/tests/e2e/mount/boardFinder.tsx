/**
 * The board's search, sort and filters alone, in a panel of a given width,
 * for a spec to measure in a real browser. The live board shows "Search by"
 * only while board embeddings are on, and the devserver ships them off, so
 * this mounts the same component with every mode offered. Everything drawn
 * and every choice made is the component's own.
 *
 * Served by Vite as source, as `compose.tsx` is.
 */
import {
  BoardFinder,
  BoardSearchNotices,
} from "@/features/kanban/BoardFinder";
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
  /** Search by meaning could not get ready. */
  meaningFailed?: PlainWords | null;
  /** A search for the box's words is on its way. */
  searching?: boolean;
}

/** What a spec may change after mounting, as the board's search would. */
export type FinderNotices = Pick<
  FinderMount,
  "gettingReady" | "meaningFailed" | "searching"
>;

declare global {
  interface Window {
    /** Changes the mounted finder's meaning-search notices. */
    setFinderNotices?: (next: FinderNotices) => void;
    /** How many times the mounted finder's "Try again" was pressed. */
    finderRetries?: number;
  }
}

function Finder({ start }: { start: FinderMount }) {
  const [filter, setFilter] = useState(start.filter);
  const [sort, setSort] = useState(start.sort);
  const [mode, setMode] = useState(start.mode);
  const [notices, setNotices] = useState<FinderNotices>({
    gettingReady: start.gettingReady ?? null,
    meaningFailed: start.meaningFailed ?? null,
    searching: start.searching ?? false,
  });
  window.setFinderNotices = setNotices;
  return (
    // Positioned and at least the panel's height, its box reaching the
    // panel's sides and foot past the gutter, as the board page's does, so
    // the notices lie over the panel's foot as they do on the board.
    <div className="relative -mx-4 flex min-h-full flex-col px-4">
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
        searching={notices.searching ?? false}
      />
      <BoardSearchNotices
        searchError={start.error}
        modeNotice={start.notice ?? null}
        gettingReady={notices.gettingReady ?? null}
        meaningFailed={notices.meaningFailed ?? null}
        onRetryMeaning={() => {
          window.finderRetries = (window.finderRetries ?? 0) + 1;
        }}
      />
      {/* What follows the finder on the board: a column and its first card,
          in the same flow, so a spec sees whatever the finder pushes. */}
      <section aria-label="Backlog" className="mt-4 flex flex-col gap-2">
        <p className="text-body font-bold">Backlog</p>
        <article
          data-testid="finder-follower"
          className="rounded-md border p-2 text-body"
        >
          A card below the search
        </article>
      </section>
    </div>
  );
}

export function mountBoardFinder(start: FinderMount): void {
  const host = document.createElement("div");
  host.setAttribute("data-testid", "finder-panel");
  // The board's own side gutter (`px-4`), at the panel's width, and the
  // view's height, scrolling as the board's panel does.
  Object.assign(host.style, {
    position: "fixed",
    top: "0",
    left: "0",
    zIndex: "40",
    width: `${start.width}px`,
    height: "100vh",
    overflowY: "auto",
    // No bar taking from the panel's width, which the specs measure.
    scrollbarWidth: "none",
    boxSizing: "border-box",
    padding: "8px 16px 0",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(<Finder start={start} />);
}
