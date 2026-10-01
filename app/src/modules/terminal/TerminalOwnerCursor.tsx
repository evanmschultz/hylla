import {
  type LiveConnection,
  tauriPhoneLinkClient,
  usePhoneLink,
} from "@/lib/remote/phoneLink";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  heldBy,
  heldByOther,
  thisDevice,
} from "@/modules/sidebar/lib/desktopSession";
import * as React from "react";
import { createPortal } from "react-dom";
import { useTerminalOwnerSlot } from "./lib/keysSlot";
import {
  DESKTOP_DEVICE,
  DESKTOP_NAME,
  type OwnerState,
  takeTerminal,
  watchTerminalOwner,
} from "./lib/terminalOwner";
import { ptyIdForLeaf, subscribePtyId } from "./lib/useTerminalSession";

/**
 * What a refused take says: short, and never silent. Named only where the name
 * is not this reader's own — a line telling you your own phone holds the
 * terminal is worse than one that names nobody.
 */
export function refusalText(refusal: unknown): string {
  const text = String(refusal);
  if (heldBy(text) === null) return "Could not take control. Try again.";
  const who = heldByOther(text);
  if (who === null) return "Someone else is typing. Try again.";
  return `${who === DESKTOP_DEVICE ? DESKTOP_NAME : who} is typing. Try again.`;
}

/**
 * The holder, never under a name this reader also answers to: the desktop
 * labels connections, not devices, so a phone that reconnected carries the
 * label of the phone reading this.
 */
export function whoHasIt(device: string): string {
  return device === thisDevice() ? "Someone else" : device;
}

/**
 * Who has this terminal, drawn over the terminal and nothing else: every other
 * part of the app stays live on both devices.
 *
 * Not ours: the view blurs and says who has it and how to take it. Ours: a
 * dot, in the spirit of the system microphone dot.
 */
export function TerminalOwnerCursor({
  pty,
  onTap,
  inStrip = true,
}: {
  pty: number | null;
  /**
   * Runs inside the tap's click, before the desktop answers: iOS raises the
   * keyboard only for a focus made there (`focusAfresh`). A refusal is shown on
   * the blur, which stays up.
   */
  onTap?: () => void;
  /** This terminal is the one on screen, so the strip's mark is its own. */
  inStrip?: boolean;
}): React.ReactElement | null {
  const strip = useTerminalOwnerSlot();
  const [state, setState] = React.useState<OwnerState>({ held: "nobody" });
  const [refused, setRefused] = React.useState<string | null>(null);

  React.useEffect(() => {
    if (pty === null) return;
    setState({ held: "nobody" });
    let drawn = "";
    return watchTerminalOwner(pty, (next) => {
      // A renewal repeats the same word; only a real change answers the tap.
      const key = JSON.stringify(next);
      if (key === drawn) return;
      drawn = key;
      setState(next);
      setRefused(null);
    });
  }, [pty]);

  if (pty === null || state.held === "nobody") return null;

  if (state.held === "me") {
    const dot = (
      <span
        aria-hidden="true"
        className="size-1.5 shrink-0 rounded-full bg-emerald-500"
      />
    );
    // Beside the terminal's name where a strip offers the place: there it
    // covers nothing. One strip serves every tab, so only the terminal on
    // screen speaks in it.
    if (strip) {
      return inStrip
        ? createPortal(
            <span
              data-testid="terminal-owner-dot"
              data-held="me"
              className="pointer-events-none inline-flex shrink-0 items-center gap-1.5 text-muted-foreground"
            >
              {dot}
              {/* A strip too narrow for the word keeps the terminal's name
                  whole and the word for a screen reader: under a big zoom the
                  two together cut the name to its first letters. */}
              <span className="@max-[22rem]:sr-only">Yours</span>
            </span>,
            strip,
          )
        : null;
    }
    return (
      <span
        data-testid="terminal-owner-dot"
        data-held="me"
        className="pointer-events-none absolute right-2 top-2 z-10 inline-flex items-center gap-1.5 rounded-full bg-background/80 px-1.5 py-0.5 text-[0.625rem] text-muted-foreground"
      >
        {dot}
        <span>Yours</span>
      </span>
    );
  }

  // The phone has no pointer to click with, and telling it to click is the
  // kind of wrong word a reader has to stop and translate.
  const how = isPhoneBuild()
    ? "Tap to take control."
    : "Click or type to take control.";

  return (
    // Never focusable: keyboard focus stays in the terminal beneath, where
    // typing takes control. The click handler is that same act by finger.
    // biome-ignore lint/a11y/useKeyWithClickEvents: never a tab stop by design; a keyboard takes control by typing into the terminal beneath.
    <div
      data-testid="terminal-owner-blur"
      data-held="them"
      role="status"
      aria-live="polite"
      // A focus change here would leave the keyboard typing into nothing:
      // the terminal underneath keeps it.
      onMouseDown={(e) => e.preventDefault()}
      // The tap is the click, never the press: see `focusAfresh`. A handler
      // that cancels the press would cancel the click with it.
      onClick={() => {
        setRefused(null);
        focusAfresh(onTap);
        takeTerminal(pty).catch((refusal: unknown) =>
          setRefused(refusalText(refusal)),
        );
      }}
      className="absolute inset-0 z-10 flex cursor-pointer select-none flex-col items-center justify-center gap-1 bg-background/50 text-center backdrop-blur-[2px]"
    >
      {/* One idea per line: who has it, then what to do. */}
      <span className="text-sm font-medium text-foreground">
        {whoHasIt(state.device)} has control.
      </span>
      <span className="text-xs text-muted-foreground">{how}</span>
      {refused !== null && (
        <span
          data-testid="terminal-owner-refused"
          role="alert"
          data-tone="error"
          className="text-xs font-medium text-destructive"
        >
          {refused}
        </span>
      )}
    </div>
  );
}

/**
 * Focuses the terminal from inside a click so that the phone's keyboard comes
 * up with it.
 *
 * iOS moves DOM focus for a `focus()` made on the press (`pointerdown`,
 * `pointerup`) but starts no keyboard for it; only the click that completes a
 * tap raises one. After a press-time focus the field is already focused, so the
 * click's own `focus()` changes nothing and raises nothing either, and the tap
 * reads as ignored until a second one. So whatever holds focus is let go
 * first: a field focused again raises nothing.
 */
export function focusAfresh(focus: (() => void) | undefined): void {
  if (!focus) return;
  const held = document.activeElement;
  if (held instanceof HTMLElement && held !== document.body) held.blur();
  focus();
}

/**
 * Whether the question "who holds this terminal?" has a second answer. Enrolment
 * says who MAY connect, so the LIVE list is what this reads.
 */
export function sharedWithAnotherDevice(live: LiveConnection[]): boolean {
  return live.length > 0;
}

/**
 * The cursor for a terminal THIS desktop owns, whose session id arrives late.
 *
 * Drawn only while a device is actually on the link. Who holds a terminal
 * nobody else can reach is not a question, and answering it would put a mark on
 * every terminal of every user who has never paired a phone.
 */
export function LeafOwnerCursor({
  leafId,
  onTap,
  inStrip,
}: {
  leafId: number;
  onTap?: () => void;
  inStrip?: boolean;
}): React.ReactElement | null {
  const pty = React.useSyncExternalStore(
    React.useCallback((cb) => subscribePtyId(leafId, cb), [leafId]),
    React.useCallback(() => ptyIdForLeaf(leafId), [leafId]),
    () => null,
  );
  const { live } = usePhoneLink(tauriPhoneLinkClient);
  if (!sharedWithAnotherDevice(live)) return null;
  return <TerminalOwnerCursor pty={pty} onTap={onTap} inStrip={inStrip} />;
}
