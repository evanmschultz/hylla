/**
 * The phone terminal's surface with its touch gestures and edit menu, under a
 * screen of text, for a spec to drive in a real browser. The phone build's
 * page needs a paired desktop to hold a terminal at all, so this mounts the
 * same bar and gestures (`ActiveTerminalKeyBar`) for a leaf with no shell
 * behind it: nothing answers in place of the desktop, and a paste that reached
 * the paste path says so through the terminal's own alert.
 *
 * The clipboard is a private one the spec fills, answered at Tauri's own
 * boundary (`terminalEditIpc.ts`), so no run reads or writes the machine's.
 *
 * Served by Vite as source, as `compose.tsx` is.
 */
// First: the terminal modules below listen for desktop events as they load.
import "./terminalEditIpc";
import "@/mobile/phoneInputs.css";
import "@/mobile/phoneSelect.css";
import type { Tab } from "@/modules/tabs";
import { ClipboardAlert } from "@/modules/terminal/components/ClipboardAlert";
import { ActiveTerminalKeyBar } from "@/modules/terminal/components/TerminalKeyBar";
import { useRef } from "react";
import { createRoot } from "react-dom/client";

/** A leaf no shell was ever started for. */
const LEAF = 1;

const TABS = [
  {
    id: 1,
    kind: "terminal",
    title: "zsh",
    paneTree: { kind: "leaf", id: LEAF },
    activeLeafId: LEAF,
  },
] as unknown as Tab[];

/** Every row full to the right edge, as a terminal's output is. */
const ROWS = Array.from({ length: 40 }, (_, i) =>
  `${i} `.padEnd(120, "terminal output "),
);

function Surface() {
  const surface = useRef<HTMLDivElement>(null);
  return (
    <>
      <div
        ref={surface}
        data-testid="terminal-surface"
        className="relative min-h-0 flex-1 overflow-hidden"
      >
        <pre className="xterm absolute inset-0 m-0 overflow-hidden font-mono text-sm">
          {ROWS.join("\n")}
        </pre>
        <ClipboardAlert />
      </div>
      <ActiveTerminalKeyBar
        tabs={TABS}
        activeId={1}
        compact
        surface={surface}
      />
    </>
  );
}

export function mountTerminalEdit(): void {
  const host = document.createElement("div");
  host.setAttribute("data-testid", "terminal-edit-host");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    display: "flex",
    flexDirection: "column",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(<Surface />);
}
