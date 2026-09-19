import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import * as React from "react";
import { describeEnd } from "./endMessage";
import {
  followsCursor,
  type GridMode,
  gridFontSize,
  pinScrollTop,
} from "./gridFit";
import type { BarKey } from "./keys";
import { MOBILE_FONT_FAMILY, type RemoteTerminal } from "./remoteTerminal";

type Props = {
  remote: RemoteTerminal;
  onBack: () => void;
};

const BAR: { key: BarKey; label: string; glyph: string }[] = [
  { key: "esc", label: "Esc", glyph: "Esc" },
  { key: "tab", label: "Tab", glyph: "Tab" },
  { key: "left", label: "Left", glyph: "←" },
  { key: "down", label: "Down", glyph: "↓" },
  { key: "up", label: "Up", glyph: "↑" },
  { key: "right", label: "Right", glyph: "→" },
];

/** Monospace faces sit near 0.6em; used where no canvas can measure (jsdom). */
const FALLBACK_ADVANCE = 0.6;
/** Row height per px of font before xterm has rendered a row to measure. */
const FALLBACK_LINE = 1.25;

function measureAdvance(): number {
  const ctx = document.createElement("canvas").getContext("2d");
  if (!ctx) return FALLBACK_ADVANCE;
  ctx.font = `100px ${MOBILE_FONT_FAMILY}`;
  const w = ctx.measureText("W".repeat(32)).width / 32 / 100;
  return w > 0 ? w : FALLBACK_ADVANCE;
}

// Keeps the soft keyboard up: focus stays in xterm's textarea.
const keepFocus = (e: React.MouseEvent) => e.preventDefault();

export function TerminalScreen({ remote, onBack }: Props): React.ReactElement {
  const scroller = React.useRef<HTMLDivElement>(null);
  const host = React.useRef<HTMLDivElement>(null);
  const state = React.useSyncExternalStore(remote.subscribe, remote.snapshot);
  // Legible by default: a wide desktop grid pans rather than shrinking to noise.
  const [mode, setMode] = React.useState<GridMode>("read");
  const [grid, setGrid] = React.useState({
    cols: remote.term.cols,
    rows: remote.term.rows,
  });

  React.useEffect(() => {
    if (host.current) remote.mount(host.current);
  }, [remote]);

  // The desktop's grid size is fixed from here; only the font follows the screen.
  React.useEffect(() => {
    const box = scroller.current;
    if (!box) return;
    const term = remote.term;
    const advance = measureAdvance();
    const rowHeight = () => {
      const screen = term.element?.querySelector(".xterm-screen");
      const h = screen?.getBoundingClientRect().height ?? 0;
      return h > 0 ? h / term.rows : 0;
    };
    let follow = true;
    const pinTarget = (rh: number) =>
      pinScrollTop(
        term.buffer.active.cursorY,
        rh,
        box.scrollHeight,
        box.clientHeight,
      );
    const pin = () => {
      // xterm paints no cursor element when unfocused; the row is exposed for a geometry check.
      box.dataset.cursorRow = String(term.buffer.active.cursorY);
      const rh = rowHeight();
      if (follow && rh > 0) box.scrollTop = pinTarget(rh);
    };
    const onScroll = () => {
      const rh = rowHeight();
      if (rh > 0) follow = followsCursor(box.scrollTop, pinTarget(rh), rh);
    };
    let frame = 0;
    const refit = () => {
      // A rotation or keyboard change moves the pin itself; the scroll it fires is not the reader looking back.
      follow = true;
      const font = term.options.fontSize ?? 0;
      const rh = rowHeight();
      const line = font > 0 && rh > 0 ? rh / font : FALLBACK_LINE;
      const size = gridFontSize(
        mode,
        { width: box.clientWidth, height: box.clientHeight },
        term.cols,
        term.rows,
        { advance, line },
      );
      if (size !== null && size !== font) term.options.fontSize = size;
      // xterm re-measures on the option change; pin once the new geometry is laid out.
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(pin);
    };
    refit();
    const ro = new ResizeObserver(refit);
    ro.observe(box);
    setGrid({ cols: term.cols, rows: term.rows });
    const sized = term.onResize(({ cols, rows }) => {
      setGrid({ cols, rows });
      refit();
    });
    const written = term.onWriteParsed(pin);
    box.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      ro.disconnect();
      sized.dispose();
      written.dispose();
      box.removeEventListener("scroll", onScroll);
    };
  }, [remote, mode]);

  const end = state.end ? describeEnd(state.end.info, state.end.error) : null;

  return (
    <section className="flex min-h-0 flex-1 flex-col">
      <header className="flex shrink-0 items-center gap-1 border-b px-1 py-0.5">
        <Button
          variant="ghost"
          className="min-h-11 px-2 [@media(max-height:500px)]:min-h-9"
          onClick={onBack}
        >
          <span aria-hidden="true">‹</span> Sessions
        </Button>
        <div className="flex min-w-0 flex-1 flex-col leading-tight">
          <span className="truncate text-sm font-medium">
            Session {remote.sessionId}
          </span>
          {/* The desktop owns the grid; saying so explains the wrapping before the reader wonders. */}
          <span
            data-testid="desktop-size"
            className="truncate text-xs text-muted-foreground"
          >
            Desktop size {grid.cols}×{grid.rows} · tap to type
          </span>
        </div>
        <Button
          variant="outline"
          className="min-h-11 px-3 [@media(max-height:500px)]:min-h-9"
          aria-pressed={mode === "fit"}
          onClick={() => setMode(mode === "fit" ? "read" : "fit")}
        >
          {mode === "fit" ? "Readable" : "Fit width"}
        </Button>
      </header>
      {end ? (
        <Alert
          variant="destructive"
          data-tone="error"
          className="mx-2 mb-2 w-auto shrink-0"
        >
          <AlertTitle>{end.title}</AlertTitle>
          <AlertDescription>{end.detail}</AlertDescription>
        </Alert>
      ) : null}
      {/* A tap is a user gesture, the only moment iOS lets focus() raise the keyboard; a pan is not a click. */}
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: keys already land in xterm's focused textarea. */}
      {/* biome-ignore lint/a11y/noStaticElementInteractions: the grid is xterm's; its textarea is the control. */}
      <div
        ref={scroller}
        data-testid="remote-grid"
        className="min-h-0 flex-1 touch-pan-x touch-pan-y overflow-auto overscroll-contain bg-[var(--terminal-background)] [&_.xterm-helper-textarea]:text-base"
        onClick={() => remote.term.focus()}
      >
        <div ref={host} className="w-max min-w-full" />
      </div>
      <div
        role="toolbar"
        aria-label="Keys"
        className="flex shrink-0 gap-1 overflow-x-auto border-t bg-background p-1 [@media(max-height:500px)]:[&_button]:min-h-9"
      >
        <Button
          variant={state.ctrl ? "default" : "outline"}
          className="min-h-11 min-w-10 px-2"
          aria-pressed={state.ctrl}
          onMouseDown={keepFocus}
          onClick={() => remote.toggleCtrl()}
        >
          Ctrl
        </Button>
        {BAR.map((k) => (
          <Button
            key={k.key}
            variant="outline"
            className="min-h-11 min-w-10 px-2"
            aria-label={k.label}
            onMouseDown={keepFocus}
            onClick={() => remote.pressKey(k.key)}
          >
            {k.glyph}
          </Button>
        ))}
        {/* iOS gives a terminal no dismiss gesture; without this the keyboard hides half the grid. */}
        <Button
          variant="outline"
          className="ml-auto min-h-11 min-w-11 px-2"
          aria-label="Hide keyboard"
          onClick={() => remote.term.blur()}
        >
          Hide
        </Button>
      </div>
    </section>
  );
}
