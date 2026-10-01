import { Button } from "@/components/ui/button";
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetDescription,
  SheetTitle,
} from "@/components/ui/sheet";
import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import {
  type ChordAction,
  type ChordContext,
  type ChordKey,
  type ChordMods,
  chordAction,
  NO_MODS,
} from "../lib/keyBar";

/** Apple's own hold-to-repeat cadence, which Blink also uses. */
const REPEAT_DELAY_MS = 500;
const REPEAT_EVERY_MS = 100;

type KeyDef = {
  /** What a screen reader says, and what tells two keys apart. */
  name: string;
  label: string;
  key: ChordKey;
  /** Modifiers the key carries by itself. */
  mods?: Partial<ChordMods>;
  /** Keeps sending while held, as a keyboard's arrow does. */
  repeats?: boolean;
};

/**
 * The delete key as the phone's own keyboard draws it. The code font's ⌫ is
 * a third the size of the letters beside it, too small to find at a glance.
 */
function BackspaceGlyph() {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width={22}
      height={22}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M8.5 5h10a2.5 2.5 0 0 1 2.5 2.5v9a2.5 2.5 0 0 1-2.5 2.5h-10L2.5 12z" />
      <path d="M11.5 9.5l5 5M16.5 9.5l-5 5" />
    </svg>
  );
}

const MODS: { mod: keyof ChordMods; label: string; name: string }[] = [
  { mod: "ctrl", label: "Ctrl", name: "Control" },
  { mod: "alt", label: "Alt", name: "Alt" },
  { mod: "shift", label: "Shift", name: "Shift" },
  { mod: "cmd", label: "Cmd", name: "Command" },
];

/**
 * The keys a phone keyboard lacks first, then the letters shells and agents
 * take a modifier with. Any other letter goes through "Use with next typed
 * key" and the phone's own keyboard.
 */
const KEYS: KeyDef[] = [
  { name: "Escape", label: "Esc", key: "esc" },
  { name: "Tab", label: "Tab", key: "tab" },
  { name: "Shift Tab", label: "⇧Tab", key: "tab", mods: { shift: true } },
  { name: "Left", label: "←", key: "left", repeats: true },
  { name: "Down", label: "↓", key: "down", repeats: true },
  { name: "Up", label: "↑", key: "up", repeats: true },
  { name: "Right", label: "→", key: "right", repeats: true },
  { name: "Enter", label: "Enter", key: "enter" },
  { name: "Backspace", label: "⌫", key: "backspace", repeats: true },
  { name: "Space", label: "Space", key: "space" },
  ...["c", "d", "z", "l", "r", "a", "e", "u", "w", "k"].map((c) => ({
    name: c.toUpperCase(),
    label: c.toUpperCase(),
    key: c,
  })),
];

/** "Ctrl + C", in the order a keyboard is read. */
export function chordLabel(mods: ChordMods, key: string | null): string {
  const parts = MODS.filter((m) => mods[m.mod]).map((m) => m.label);
  if (key !== null) parts.push(key);
  return parts.join(" + ");
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id} className="flex flex-col gap-1">
      <h3 id={id} className="font-medium text-muted-foreground text-xs">
        {title}
      </h3>
      <div className="flex flex-wrap gap-1.5">{children}</div>
    </section>
  );
}

/**
 * One key. With nothing held it sends on the press and, where a keyboard's
 * key would, keeps sending while held; with a modifier held it is picked.
 */
function KeyButton({
  def,
  picked,
  picking,
  onSend,
  onPick,
}: {
  def: KeyDef;
  picked: boolean;
  picking: boolean;
  onSend: () => void;
  onPick: () => void;
}) {
  const delay = useRef<ReturnType<typeof setTimeout> | null>(null);
  const every = useRef<ReturnType<typeof setInterval> | null>(null);
  const sentByPointer = useRef(false);
  const send = useRef(onSend);
  send.current = onSend;
  const stop = () => {
    if (delay.current) clearTimeout(delay.current);
    if (every.current) clearInterval(every.current);
    delay.current = null;
    every.current = null;
  };
  useEffect(
    () => () => {
      if (delay.current) clearTimeout(delay.current);
      if (every.current) clearInterval(every.current);
    },
    [],
  );
  const repeats = def.repeats === true && !picking;
  return (
    <Button
      variant={picked ? "default" : "outline"}
      size="touch"
      className="font-mono"
      data-testid={`terminal-key-${def.name}`}
      aria-label={def.name}
      aria-pressed={picking ? picked : undefined}
      onContextMenu={(e) => e.preventDefault()}
      onPointerDown={
        repeats
          ? () => {
              stop();
              sentByPointer.current = true;
              send.current();
              delay.current = setTimeout(() => {
                send.current();
                every.current = setInterval(
                  () => send.current(),
                  REPEAT_EVERY_MS,
                );
              }, REPEAT_DELAY_MS);
            }
          : undefined
      }
      onPointerUp={stop}
      onPointerCancel={stop}
      onPointerLeave={stop}
      onClick={() => {
        if (picking) {
          onPick();
          return;
        }
        // A hardware-keyboard or assistive activation has no pointer press.
        if (sentByPointer.current) {
          sentByPointer.current = false;
          return;
        }
        send.current();
      }}
    >
      {def.key === "backspace" ? <BackspaceGlyph /> : def.label}
    </Button>
  );
}

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Read at each send: the program on screen decides how a key is encoded. */
  context: () => ChordContext;
  /** Cmd exists only on a Mac's keyboard. */
  desktopIsMac: boolean;
  onAction: (action: Exclude<ChordAction, { kind: "none" }>) => void;
  /** Ctrl or Alt held for the next key typed on the soft keyboard. */
  onArm: (mods: { ctrl: boolean; alt: boolean }) => void;
  onPaste: () => void;
  onCompose: () => void;
  onRedraw: () => void;
  /** Reports the sheet's own height, so the terminal can stay above it. */
  onHeight?: (px: number) => void;
};

/**
 * The keys a phone keyboard lacks, on request instead of in a standing row:
 * the row took two rows of every terminal for keys used now and then.
 *
 * One set of keys serves both uses. With nothing held, a key is sent the
 * moment it is tapped. With Ctrl, Alt, Shift or Cmd held, a key is picked and
 * the combination goes on Send, so it can be read before it is sent.
 */
export function TerminalKeySheet({
  open,
  onOpenChange,
  context,
  desktopIsMac,
  onAction,
  onArm,
  onPaste,
  onCompose,
  onRedraw,
  onHeight,
}: Props) {
  const [mods, setMods] = useState<ChordMods>(NO_MODS);
  const [picked, setPicked] = useState<string | null>(null);
  // Radix mounts the sheet after this component's own first effect, so the
  // element is taken when it arrives rather than looked up once.
  const [content, setContent] = useState<HTMLElement | null>(null);
  const heightRef = useRef(onHeight);
  heightRef.current = onHeight;

  useEffect(() => {
    if (!open || !content) {
      heightRef.current?.(0);
      return;
    }
    const say = () => heightRef.current?.(content.offsetHeight);
    say();
    const ro = new ResizeObserver(say);
    ro.observe(content);
    return () => ro.disconnect();
  }, [open, content]);

  const holding = MODS.some((m) => mods[m.mod]);
  const def = KEYS.find((k) => k.name === picked) ?? null;
  const chordMods = def ? { ...mods, ...def.mods } : mods;
  const action = def ? chordAction(chordMods, def.key, context()) : null;
  const blocked = action?.kind === "none" ? action.why : null;
  const canSend = holding && action !== null && action.kind !== "none";
  // The soft keyboard types through xterm, which knows Ctrl and Alt only.
  const canArm = holding && def === null && !mods.shift && !mods.cmd;
  const chord = chordLabel(mods, def?.label ?? null);

  const close = () => onOpenChange(false);
  const reset = () => {
    setMods(NO_MODS);
    setPicked(null);
  };
  const sendNow = (k: KeyDef) => {
    const now = chordAction({ ...NO_MODS, ...k.mods }, k.key, context());
    if (now.kind !== "none") onAction(now);
  };

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        ref={setContent}
        side="bottom"
        showCloseButton={false}
        // The terminal above stays readable: a key is pressed to see what it
        // does there. The clear layer still closes the sheet on a tap.
        overlayClassName="bg-transparent supports-backdrop-filter:backdrop-blur-none"
        // The terminal takes focus back itself, inside the closing tap; the
        // button under the sheet would not raise the keyboard.
        onCloseAutoFocus={(e) => e.preventDefault()}
        data-terminal-keys-sheet
        className="gap-0"
      >
        {/* The sheet clears the home bar and the notch itself. The keys' own
            margin is what that leaves short of the usual one, never both
            added up: sideways on a zoomed phone a row of keys is all the
            height there is to give. */}
        <div
          data-keys-body
          className="flex min-h-0 flex-col gap-2 pt-2 pr-[max(0px,calc(--spacing(3)-var(--safe-right)))] pb-[max(0px,calc(--spacing(2)-var(--safe-bottom)))] pl-[max(0px,calc(--spacing(3)-var(--safe-left)))]"
        >
          {/* The modifiers stay put with Close: what is held is read against
            every key below it, however far those scroll. Upright they take
            a line of their own under the title; sideways there is width for
            one line and no height for two (`phoneInputs.css`). */}
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-2">
            <SheetTitle>Keys</SheetTitle>
            <SheetClose asChild>
              <Button data-keys-close variant="outline" size="touch">
                Close
              </Button>
            </SheetClose>
            <div data-keys-hold className="basis-full">
              <Group title="Hold">
                {MODS.filter((m) => m.mod !== "cmd" || desktopIsMac).map(
                  (m) => (
                    <Button
                      key={m.mod}
                      variant={mods[m.mod] ? "default" : "outline"}
                      size="touch"
                      className="font-mono"
                      data-testid={`terminal-key-${m.name}`}
                      aria-label={m.name}
                      aria-pressed={mods[m.mod]}
                      onClick={() =>
                        setMods((now) => ({ ...now, [m.mod]: !now[m.mod] }))
                      }
                    >
                      {m.label}
                    </Button>
                  ),
                )}
              </Group>
            </div>
          </div>
          <SheetDescription className="sr-only">
            Send a key or a key combination to the terminal.
          </SheetDescription>

          {/* On a zoomed phone the keys outgrow the screen. They scroll here,
            up and down, so Close above and Send below never leave it. */}
          <div
            data-testid="terminal-keys-scroller"
            className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto overscroll-contain"
          >
            <Group title="Key">
              {KEYS.map((k) => (
                <KeyButton
                  key={k.name}
                  def={k}
                  picking={holding}
                  picked={holding && picked === k.name}
                  onSend={() => sendNow(k)}
                  onPick={() =>
                    setPicked((now) => (now === k.name ? null : k.name))
                  }
                />
              ))}
            </Group>

            <Group title="More">
              <Button
                variant="outline"
                size="touch"
                className="font-mono"
                onClick={() => {
                  onPaste();
                  close();
                }}
              >
                Paste
              </Button>
              <Button
                variant="outline"
                size="touch"
                className="font-mono"
                onClick={onCompose}
              >
                Compose
              </Button>
              <Button
                variant="outline"
                size="touch"
                className="font-mono"
                title="Repaint the screen"
                onClick={onRedraw}
              >
                Redraw
              </Button>
            </Group>
          </div>

          <div data-keys-foot className="flex shrink-0 flex-col gap-1">
            <p
              role="status"
              data-testid="chord-preview"
              // One line of one height, whatever it says: a taller line, or a
              // second one, moves every key above it.
              className="h-5 truncate text-sm leading-5"
            >
              {!holding ? (
                "Tap a key to send it."
              ) : def === null ? (
                <>
                  <span className="font-mono">{chord} + …</span> Pick a key.
                </>
              ) : (
                <span className="font-mono">{chord}</span>
              )}
            </p>
            {/* Every line and button below keeps its place whether or not it
              has anything to say: the sheet is anchored at the bottom, so a
              row appearing here would move every key above it from under
              the finger that just picked Ctrl. */}
            <p
              role={holding && blocked ? "alert" : undefined}
              data-tone={holding && blocked ? "error" : undefined}
              className="h-4 text-destructive text-xs leading-4"
            >
              {holding && blocked ? blocked : null}
            </p>
            <div className="flex flex-wrap gap-1.5">
              <Button
                size="touch"
                className="min-w-14 flex-1"
                disabled={!canSend}
                onClick={() => {
                  if (action === null || action.kind === "none") return;
                  onAction(action);
                  reset();
                  close();
                }}
              >
                Send
              </Button>
              <Button
                variant="outline"
                size="touch"
                disabled={!canArm}
                title="Hold these for the next key typed on the keyboard"
                onClick={() => {
                  onArm({ ctrl: mods.ctrl, alt: mods.alt });
                  reset();
                  close();
                }}
              >
                Type the key
              </Button>
              <Button
                variant="ghost"
                size="touch"
                disabled={!holding}
                onClick={reset}
              >
                Clear
              </Button>
            </div>
          </div>
        </div>
      </SheetContent>
    </Sheet>
  );
}
