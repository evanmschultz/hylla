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
import { TerminalKeySheet } from "@/modules/terminal/components/TerminalKeySheet";
import type { ChordAction } from "@/modules/terminal/lib/keyBar";
import { useState } from "react";
import { createRoot } from "react-dom/client";

type Sent = Exclude<ChordAction, { kind: "none" }>;

declare global {
  interface Window {
    __terminalKeys: Sent[];
  }
}

function Keys() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        variant="outline"
        size="touch"
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen(true)}
      >
        Keys
      </Button>
      <TerminalKeySheet
        open={open}
        onOpenChange={setOpen}
        context={() => ({
          applicationCursor: false,
          altScreen: false,
          desktopIsMac: true,
        })}
        desktopIsMac
        macKeyNames
        onAction={(action) => window.__terminalKeys.push(action)}
        onArm={() => {}}
        onPaste={() => {}}
        onCompose={() => {}}
        onRedraw={() => {}}
      />
    </>
  );
}

export function mountTerminalKeys(): void {
  window.__terminalKeys = [];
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
  createRoot(host).render(<Keys />);
}
