import {
  type LiveConnection,
  tauriPhoneLinkClient,
  usePhoneLink,
} from "@/lib/remote/phoneLink";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  refusalText,
  standHeldRefusal,
  whoHasIt,
} from "@/modules/sidebar/lib/desktopSession";
import * as React from "react";
import { createPortal } from "react-dom";
import { computerWord, useDesktopName } from "./lib/desktopName";
import {
  clearHeldRefusal,
  clearUnclockedRefusal,
  heldRefusal,
  onHeldRefusals,
  renewHeldRefusal,
} from "./lib/heldRefusal";
import { useTerminalOwnerSlot } from "./lib/keysSlot";
import {
  DESKTOP_CONNECTION,
  myConnection,
  type OwnerState,
  onTypingRefused,
  takeTerminal,
  watchTerminalOwner,
} from "./lib/terminalOwner";
import { ptyIdForLeaf, subscribePtyId } from "./lib/useTerminalSession";
import { CoverOnTouch, TerminalCover } from "./TerminalCover";

export { refusalText, whoHasIt };

/**
 * Who has this terminal, drawn over the terminal and nothing else: every other
 * part of the app stays live on both devices.
 *
 * Not ours: the view blurs and says who has it and how to take it, a bar of
 * those words while its rows are being read. Ours: a dot, in the spirit of
 * the system microphone dot.
 */
export function TerminalOwnerCursor({
  pty,
  onTap,
  onLose,
  inStrip = true,
  live,
  surface,
}: {
  pty: number | null;
  /**
   * The desktop pane this cursor marks. A click on it before any cover is up
   * (the owner word still on its way) asks for control as a click on the
   * cover does, so a click inside another device's opener hold is refused in
   * words like any other (DL-685 item 1).
   */
  surface?: React.RefObject<HTMLElement | null>;
  /**
   * Who is on the link now, where this app can read it (the desktop). A
   * device with control that is not on it still has control (DL-660), and is
   * said to be away. With nobody on it, this app's own control is no question
   * worth a mark.
   */
  live?: readonly LiveConnection[];
  /**
   * Runs when another device takes control from this one. A phone puts its
   * keyboard away there: what it types no longer goes in.
   */
  onLose?: () => void;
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
  const touch = React.useContext(CoverOnTouch) !== null;
  const [state, setState] = React.useState<OwnerState>({ held: "nobody" });
  // The refusal standing on this terminal, which the band above it says too:
  // one record and one clock, so the two never disagree (`heldRefusal.ts`).
  const refused = React.useSyncExternalStore(
    onHeldRefusals,
    () => (pty === null ? null : heldRefusal(pty)),
    () => null,
  );
  const setRefused = React.useCallback(
    (refusal: unknown) => {
      if (pty === null) return;
      standHeldRefusal(pty, refusal);
    },
    [pty],
  );
  const computer = useDesktopName();
  // Heard without watching again: a new function each render is no new pty.
  const onLoseRef = React.useRef(onLose);
  onLoseRef.current = onLose;
  // Until when another device's burst holds this terminal, as last heard.
  const typingUntil = React.useRef(0);

  // Only while the cover is up: a refusal with nothing drawn to carry it is
  // said in the pane instead.
  const covered = state.held === "them";
  // Words with no clock of their own stand on the cover: they go with it.
  React.useEffect(() => {
    if (pty === null || !covered) return;
    return () => clearHeldRefusal(pty);
  }, [pty, covered]);
  // Going to another tab or terminal is the person's next act: words with
  // no clock go then, though this pane stays mounted, hidden, cover and all.
  React.useEffect(() => {
    if (pty === null || !inStrip) return;
    return () => clearUnclockedRefusal(pty);
  }, [pty, inStrip]);
  React.useEffect(() => {
    if (pty === null || !covered) return;
    return onTypingRefused((about, refusal) => {
      if (about !== pty) return false;
      setRefused(refusal);
      return true;
    });
  }, [pty, covered, setRefused]);

  React.useEffect(() => {
    if (pty === null) return;
    setState({ held: "nobody" });
    let drawn = "";
    let mine = false;
    return watchTerminalOwner(
      pty,
      (next) => {
        // A renewal repeats the same word; only a real change answers the tap.
        const key = JSON.stringify(next);
        if (key === drawn) return;
        drawn = key;
        if (mine && next.held === "them") onLoseRef.current?.();
        mine = next.held === "me";
        setState(next);
        // Control came here: no hold stands between this device and the shell.
        if (next.held === "me") clearHeldRefusal(pty);
      },
      // A typist still typing still holds: a refusal it caused stays true.
      (word) => {
        const typist = word?.holder ?? null;
        typingUntil.current =
          typist !== null && typist.connection !== myConnection()
            ? Date.now() + (word?.holdMs ?? 0)
            : 0;
        if (typist !== null)
          renewHeldRefusal(pty, typist.connection, word?.holdMs ?? 0);
      },
    );
  }, [pty]);

  // A desktop click before any cover is up. Only while another device is on
  // the link: with none, nobody else can hold the terminal, and the computer
  // is not asked about every click.
  const desktopClick =
    !touch &&
    !isPhoneBuild() &&
    state.held === "nobody" &&
    live !== undefined &&
    sharedWithAnotherDevice(live);
  React.useEffect(() => {
    const el = surface?.current;
    if (pty === null || !desktopClick || !el) return;
    const ask = () => {
      takeTerminal(pty).catch((refusal: unknown) => setRefused(refusal));
    };
    el.addEventListener("pointerdown", ask, true);
    return () => el.removeEventListener("pointerdown", ask, true);
  }, [pty, desktopClick, surface, setRefused]);

  if (pty === null || state.held === "nobody") return null;

  if (state.held === "me") {
    if (live !== undefined && !sharedWithAnotherDevice(live)) return null;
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
              {/* Always the word: a dot alone says nothing to a reader who
                  does not already know what it stands for. A narrow strip
                  puts it on a line of its own under the name. */}
              <span data-testid="terminal-owner-word">Yours</span>
            </span>,
            strip,
          )
        : null;
    }
    return (
      <span
        data-testid="terminal-owner-dot"
        data-held="me"
        className="pointer-events-none absolute right-2 top-2 z-10 inline-flex items-center gap-1.5 rounded-sm bg-background/80 px-1.5 py-0.5 text-small text-muted-foreground"
      >
        {dot}
        <span>Yours</span>
      </span>
    );
  }

  // A finger has no pointer to click with, and telling it to click is the
  // kind of wrong word a reader has to stop and translate.
  const how =
    touch || isPhoneBuild()
      ? "Tap to take control."
      : "Click or type to take control.";
  const away =
    live !== undefined &&
    state.connection !== DESKTOP_CONNECTION &&
    !live.some((c) => c.connection === state.connection);
  // The computer by the one name every line uses for it (DL-685 item 4).
  const who =
    state.connection === DESKTOP_CONNECTION
      ? computerWord(true, computer)
      : whoHasIt(state.device);

  return (
    // Keyboard focus stays in the terminal beneath, where typing takes
    // control. The tap is that same act by finger.
    <TerminalCover
      testId="terminal-owner-blur"
      attrs={{ "data-held": "them" }}
      layer="z-10"
      wash="bg-background/50"
      // The tap is the click, never the press: see `focusAfresh`. A handler
      // that cancels the press would cancel the click with it.
      // A standing refusal stays until the take answers: until then it is
      // still true, and the answer replaces it either way.
      onClick={() => {
        // A keyboard over a terminal its typing cannot reach is in the way.
        // A tap sure to be refused (the other device types now) raises none;
        // one refused unforeseen puts it away again.
        const keyboard = touch || isPhoneBuild();
        const foretold = keyboard && Date.now() < typingUntil.current;
        if (!foretold) focusAfresh(onTap);
        takeTerminal(pty).catch((refusal: unknown) => {
          setRefused(refusal);
          if (keyboard && !foretold) onLoseRef.current?.();
        });
      }}
    >
      {/* One idea per line: who has it, then what to do. */}
      <span className="text-body text-foreground">
        {who} has control{away ? " · not connected" : ""}.
      </span>
      <span className="text-small text-muted-foreground">{how}</span>
      {refused !== null && (
        <span
          data-testid="terminal-owner-refused"
          role="alert"
          data-tone="error"
          className="text-body font-bold text-destructive"
        >
          {refused}
        </span>
      )}
    </TerminalCover>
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
export function sharedWithAnotherDevice(
  live: readonly LiveConnection[],
): boolean {
  return live.length > 0;
}

/**
 * The cursor for a terminal THIS desktop owns, whose session id arrives late.
 *
 * Its own control is marked only while a device is on the link: who holds a
 * terminal nobody else can reach is not a question, and answering it would put
 * a mark on every terminal of every user who has never paired a phone. A phone
 * with control is drawn whether or not it is on the link, because control
 * outlives the link (DL-660).
 */
export function LeafOwnerCursor({
  leafId,
  onTap,
  onLose,
  inStrip,
  surface,
}: {
  leafId: number;
  onTap?: () => void;
  onLose?: () => void;
  inStrip?: boolean;
  surface?: React.RefObject<HTMLElement | null>;
}): React.ReactElement | null {
  const pty = React.useSyncExternalStore(
    React.useCallback((cb) => subscribePtyId(leafId, cb), [leafId]),
    React.useCallback(() => ptyIdForLeaf(leafId), [leafId]),
    () => null,
  );
  const { live } = usePhoneLink(tauriPhoneLinkClient);
  // A phone reads no link list of its own: only the desktop knows who is on it.
  if (isPhoneBuild() && !sharedWithAnotherDevice(live)) return null;
  return (
    <TerminalOwnerCursor
      pty={pty}
      onTap={onTap}
      onLose={onLose}
      inStrip={inStrip}
      live={live}
      surface={surface}
    />
  );
}
