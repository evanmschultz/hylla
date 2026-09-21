import {
  type LiveConnection,
  tauriPhoneLinkClient,
  usePhoneLink,
} from "@/lib/remote/phoneLink";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import * as React from "react";
import {
  type OwnerState,
  takeTerminal,
  watchTerminalOwner,
} from "./lib/terminalOwner";
import { ptyIdForLeaf, subscribePtyId } from "./lib/useTerminalSession";

/**
 * Who holds this terminal, drawn over the terminal and nothing else: every
 * other part of the app stays live on both devices while the other side types.
 *
 * Not held here: the view dims and says, in three words, that using it takes it
 * back. Held here: a dot, in the spirit of the system microphone dot — present
 * enough to notice, quiet enough to ignore.
 */
export function TerminalOwnerCursor({
  pty,
  onTaken,
}: {
  pty: number | null;
  /** Focus follows the take, so the next keystroke lands in the terminal. */
  onTaken?: () => void;
}): React.ReactElement | null {
  const [state, setState] = React.useState<OwnerState>({ held: "nobody" });

  React.useEffect(() => {
    if (pty === null) return;
    setState({ held: "nobody" });
    return watchTerminalOwner(pty, setState);
  }, [pty]);

  if (pty === null || state.held === "nobody") return null;

  // The phone has no pointer to click with, and telling it to click is the
  // kind of wrong word a reader has to stop and translate.
  const take = isPhoneBuild() ? "Tap or type" : "Click or type";

  if (state.held === "me") {
    return (
      <span
        data-testid="terminal-owner-dot"
        data-held="me"
        className="pointer-events-none absolute right-2 top-2 z-10 inline-flex items-center gap-1.5 rounded-full bg-background/80 px-1.5 py-0.5 text-[10px] text-muted-foreground"
      >
        <span
          aria-hidden="true"
          className="size-1.5 shrink-0 rounded-full bg-emerald-500"
        />
        <span>Yours</span>
      </span>
    );
  }

  return (
    <button
      type="button"
      data-testid="terminal-owner-blur"
      data-held="them"
      // The blur is paint. Keyboard focus stays in the terminal underneath, so
      // typing here takes the session back without touching this at all.
      onPointerDown={() => {
        void takeTerminal(pty).catch(() => {});
        onTaken?.();
      }}
      aria-label={`${state.device} is typing. ${take} to take this terminal.`}
      className="absolute inset-0 z-10 flex cursor-pointer flex-col items-center justify-center gap-1 bg-background/50 text-center backdrop-blur-[2px]"
    >
      {/* Three words, then the device on its own line: one idea per line. */}
      <span className="text-sm font-medium text-foreground">{take}</span>
      <span className="text-xs text-muted-foreground">
        {state.device} is typing
      </span>
    </button>
  );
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
  onTaken,
}: {
  leafId: number;
  onTaken?: () => void;
}): React.ReactElement | null {
  const pty = React.useSyncExternalStore(
    React.useCallback((cb) => subscribePtyId(leafId, cb), [leafId]),
    React.useCallback(() => ptyIdForLeaf(leafId), [leafId]),
    () => null,
  );
  const { live } = usePhoneLink(tauriPhoneLinkClient);
  if (!sharedWithAnotherDevice(live)) return null;
  return <TerminalOwnerCursor pty={pty} onTaken={onTaken} />;
}
