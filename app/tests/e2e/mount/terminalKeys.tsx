/**
 * The terminal's keys sheet, alone, for a spec to drive in a real browser. The
 * phone build's own page needs a paired desktop and a live terminal; this
 * mounts the same sheet behind a button, and records what it would send.
 *
 * Served by Vite as source: a spec imports it into a page of the app, so the
 * app's own stylesheet lays it out.
 */
import "@/mobile/phoneInputs.css";
import { Button } from "@/components/ui/button";
import { MobileShell } from "@/mobile/MobileShell";
import { DEFAULT_PHONE_CONTEXT, PHONE_BARS } from "@/modules/phoneNav/bar";
import { PhoneTabBar } from "@/modules/phoneNav/PhoneTabBar";
import { TerminalKeySheet } from "@/modules/terminal/components/TerminalKeySheet";
import type { ChordAction } from "@/modules/terminal/lib/keyBar";
import { useState } from "react";
import { createRoot } from "react-dom/client";

type Sent = Exclude<ChordAction, { kind: "none" }>;

declare global {
  interface Window {
    __terminalKeys: Sent[];
    /** Each of the sheet's actions that is not a key, by name, as taken. */
    __terminalKeyActions: string[];
  }
}

/**
 * `mac` false stands for a desktop that is not a Mac: Ctrl and Alt, no Command.
 * `openLate` opens the sheet a frame after the press, as a loaded phone does,
 * so its enter animation does not exist yet when the press returns.
 */
function Keys({ mac = true, openLate = false }: KeysOptions) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        variant="outline"
        size="touch"
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() =>
          openLate ? requestAnimationFrame(() => setOpen(true)) : setOpen(true)
        }
      >
        Keys
      </Button>
      <TerminalKeySheet
        open={open}
        onOpenChange={setOpen}
        context={() => ({
          applicationCursor: false,
          altScreen: false,
          desktopIsMac: mac,
        })}
        desktopIsMac={mac}
        macKeyNames={mac}
        onAction={(action) => window.__terminalKeys.push(action)}
        onArm={() => window.__terminalKeyActions.push("arm")}
        onPaste={() => window.__terminalKeyActions.push("paste")}
        onCompose={() => window.__terminalKeyActions.push("compose")}
        onRedraw={() => window.__terminalKeyActions.push("redraw")}
      />
    </>
  );
}

interface KeysOptions {
  mac?: boolean;
  openLate?: boolean;
}

export function mountTerminalKeys(mac = true, openLate = false): void {
  window.__terminalKeys = [];
  window.__terminalKeyActions = [];
  const host = document.createElement("div");
  host.setAttribute("data-testid", "terminal-keys-host");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    display: "flex",
    alignItems: "flex-end",
    justifyContent: "flex-end",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(<Keys mac={mac} openLate={openLate} />);
}

/**
 * The same sheet inside the phone's own frame (`MobileShell`, inset by the
 * safe areas) with its tab bar at the bottom, as a terminal screen draws it:
 * for what the sheet must clear down there.
 */
export function mountTerminalKeysInShell(): void {
  window.__terminalKeys = [];
  window.__terminalKeyActions = [];
  const host = document.createElement("div");
  host.setAttribute("data-testid", "terminal-keys-host");
  document.body.append(host);
  const items = PHONE_BARS[DEFAULT_PHONE_CONTEXT].map((item) => ({
    item,
    state: { current: item.marks === "terminal", expanded: undefined },
  }));
  createRoot(host).render(
    <MobileShell>
      <div className="flex min-h-0 flex-1 items-end justify-end p-2">
        <Keys />
      </div>
      <PhoneTabBar items={items} onTap={() => {}} />
    </MobileShell>,
  );
}
