/**
 * A phone terminal's grid under one of its covers, for a spec to read in a
 * real engine: a real xterm holding 400 lines, the real "has control" or
 * "Not live" cover over it, and the phone's own drag handler on the surface.
 * The phone build's page needs a paired desktop to hold a terminal at all, so
 * the pieces `TerminalPane` puts together are put together here: the covers
 * are told a finger drives the grid, and a drag, or a view back in the
 * history, means the rows are being read (DL-526).
 *
 * Served by Vite as source, as `terminalOwner.tsx` is.
 */
import "@xterm/xterm/css/xterm.css";
import {
  HistoryTopNote,
  useCoverClearsNote,
} from "@/modules/terminal/HistoryTopNote";
import { readingBack } from "@/modules/terminal/lib/useHistoryTop";
import { trackTouchScroll } from "@/modules/terminal/lib/touchScroll";
import { MirrorNotLive } from "@/modules/terminal/MirrorNotLive";
import { CoverOnTouch } from "@/modules/terminal/TerminalCover";
import { TerminalOwnerCursor } from "@/modules/terminal/TerminalOwnerCursor";
import { Terminal } from "@xterm/xterm";
import { useEffect, useMemo, useRef, useState } from "react";
import { createRoot } from "react-dom/client";

const PTY = 1;
/** Another device's connection: the phone in the desktop's own numbering. */
const PHONE = { device: "iPhone", connection: 5 };

type Invoke = (cmd: string, args?: unknown) => Promise<unknown>;

/** One drawn row, as the page lays it out. */
function rowHeight(term: Terminal): number {
  const row = term.element?.querySelector(".xterm-rows > div");
  return row?.getBoundingClientRect().height ?? 0;
}

function Pane({ cover, cut }: { cover: "owner" | "not-live"; cut: boolean }) {
  const surface = useRef<HTMLDivElement>(null);
  const view = useRef<HTMLDivElement>(null);
  const note = useRef<HTMLParagraphElement>(null);
  const host = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState(false);
  const [back, setBack] = useState(false);
  // A cut history: this page holds only the newest part, so its oldest row
  // is the top of what it has.
  const [top, setTop] = useState(false);
  const touch = useMemo(
    () => ({ reading: dragging || back }),
    [dragging, back],
  );
  const noted = cut && top;
  useCoverClearsNote(noted, surface, view, note);

  useEffect(() => {
    const el = surface.current;
    const into = host.current;
    if (!el || !into) return;
    const term = new Terminal({
      rows: 20,
      cols: 40,
      scrollback: 1000,
      fontSize: 14,
    });
    term.open(into);
    // As tall as the pane, as the phone's own fit draws it: the cover's words
    // then sit over rows, where a reader meets them.
    const row = rowHeight(term);
    if (row > 0) term.resize(40, Math.floor(el.clientHeight / row));
    const lines = Array.from({ length: 400 }, (_, i) => `line ${i} of history`);
    term.write(lines.join("\r\n"), () => {
      (window as unknown as { __term: Terminal }).__term = term;
    });
    const scrolled = term.onScroll(() => {
      setBack(readingBack(term));
      setTop(term.buffer.active.viewportY === 0);
    });
    const off = trackTouchScroll(el, {
      term: () => term,
      rowHeight: () => rowHeight(term),
      onDrag: setDragging,
    });
    return () => {
      off();
      scrolled.dispose();
      term.dispose();
    };
  }, []);

  return (
    <div
      ref={surface}
      data-testid="cover-surface"
      className="relative min-h-0 flex-1 overflow-hidden"
      style={{ touchAction: "none" }}
    >
      {/* The note sits in the scroll ahead of the grid, as the pane's does. */}
      <div
        ref={view}
        data-testid="cover-view"
        className="h-full w-full overflow-auto"
      >
        {noted ? <HistoryTopNote ref={note} /> : null}
        <div ref={host} className="h-full w-full" />
      </div>
      <CoverOnTouch.Provider value={touch}>
        {cover === "owner" ? (
          <TerminalOwnerCursor pty={PTY} />
        ) : (
          <MirrorNotLive />
        )}
      </CoverOnTouch.Provider>
    </div>
  );
}

export function mountTerminalCover(
  cover: "owner" | "not-live",
  cut = false,
): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const rest = internals.invoke;
  internals.invoke = async (cmd, args) => {
    if (cmd === "terminal_owner")
      return { pty: PTY, holdMs: 400, holder: null, owner: PHONE };
    // Counted for the spec: a tap on the cover asks for the terminal.
    if (cmd === "terminal_take") {
      const w = window as unknown as { __takes?: number };
      w.__takes = (w.__takes ?? 0) + 1;
      return null;
    }
    if (cmd === "desktop_name") return "Evans-MacBook-Pro";
    return rest(cmd, args);
  };

  const root = document.createElement("div");
  root.setAttribute("data-testid", "cover-host");
  Object.assign(root.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    display: "flex",
    flexDirection: "column",
    background: "var(--background)",
  });
  document.body.append(root);
  createRoot(root).render(<Pane cover={cover} cut={cut} />);
}
