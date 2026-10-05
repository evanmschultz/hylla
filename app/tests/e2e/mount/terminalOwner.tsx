/**
 * The phone's status strip under a terminal full of text, with what the
 * terminal puts in it: the mark that says this device holds the terminal, and
 * the terminal's own two buttons. For a spec to measure in a real browser. The
 * phone build's own page needs a paired desktop to hold a terminal at all;
 * here the desktop's answer is given in its place.
 *
 * Served by Vite as source, as `terminalKeys.tsx` is.
 */
import "@/mobile/phoneInputs.css";
import { StatusBar } from "@/modules/statusbar";
import { TerminalKeyBar } from "@/modules/terminal/components/TerminalKeyBar";
import { TerminalOwnerCursor } from "@/modules/terminal/TerminalOwnerCursor";
import { createRoot } from "react-dom/client";

const PTY = 1;
/** A leaf no renderer is bound to: the buttons draw, and press nothing. */
const LEAF = 1;
/** The desktop's own connection, which a page that is no phone build holds. */
const MINE = { device: "this Mac", connection: 0 };

type Invoke = (cmd: string, args?: unknown) => Promise<unknown>;

/** Every row full to the right edge, as a terminal's output is. */
const ROWS = Array.from({ length: 40 }, (_, i) =>
  `${i} `.padEnd(120, "terminal output "),
);

export function mountTerminalOwner(
  options: {
    name?: string;
    saveDirty?: boolean;
    /** No status strip: the terminal's buttons take a strip of their own. */
    ownStrip?: boolean;
    /** The phone's strip, which draws no path (`App` says so on the phone). */
    phone?: boolean;
    /** A screen that puts nothing in the strip, as the board does. */
    bare?: boolean;
  } = {},
): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const rest = internals.invoke;
  internals.invoke = async (cmd, args) =>
    cmd === "terminal_owner"
      ? { pty: PTY, holdMs: 400, holder: MINE, owner: MINE }
      : rest(cmd, args);

  const host = document.createElement("div");
  host.setAttribute("data-testid", "owner-host");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    display: "flex",
    flexDirection: "column",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(
    <>
      <div className="relative min-h-0 flex-1 overflow-hidden">
        <pre
          data-testid="owner-terminal-text"
          className="absolute inset-0 m-0 overflow-hidden font-mono text-sm"
        >
          {ROWS.join("\n")}
        </pre>
        {options.bare ? null : <TerminalOwnerCursor pty={PTY} />}
      </div>
      {options.bare ? null : <TerminalKeyBar leafId={LEAF} />}
      {options.ownStrip ? null : (
        <div data-testid="owner-strip">
          <StatusBar
            compact
            cwd={null}
            home={null}
            fallbackLabel={options.name ?? "desktop 6"}
            onCd={() => {}}
            onWorkspaceChange={() => {}}
            onOpenMini={() => {}}
            hasComposer={false}
            privateActive={false}
            saveDirty={options.saveDirty ?? false}
            onSave={() => {}}
            showPath={options.phone !== true}
            showStatus={options.phone !== true}
          />
        </div>
      )}
    </>,
  );
}
