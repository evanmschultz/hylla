import { Button } from "@/components/ui/button";
import { FoldBar } from "@/components/ui/fold-bar";
import { FoldToggle } from "@/components/ui/fold-toggle";
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetDescription,
  SheetTitle,
} from "@/components/ui/sheet";
import { labelInName } from "@/lib/labelInName";
import { cn } from "@/lib/utils";
import ArrowDown01Icon from "@hugeicons/core-free-icons/ArrowDown01Icon";
import ArrowRightToLineIcon from "@hugeicons/core-free-icons/ArrowRightToLineIcon";
import ArrowUp01Icon from "@hugeicons/core-free-icons/ArrowUp01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ComponentProps,
  type ReactNode,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import {
  type ChordAction,
  type ChordContext,
  type ChordKey,
  type ChordMods,
  chordAction,
  NO_MODS,
} from "../lib/keyBar";
import { useTap } from "../lib/useTap";

/** Apple's own hold-to-repeat cadence, which Blink also uses. */
const REPEAT_DELAY_MS = 500;
const REPEAT_EVERY_MS = 100;

type KeyDef = {
  /**
   * What a screen reader says, and what tells two keys apart. Where the label
   * shows words the name lacks ("Ctrl"), they lead the name (`labelInName`).
   */
  name: string;
  label: string;
  key: ChordKey;
  /** Modifiers the key carries by itself. */
  mods?: Partial<ChordMods>;
  /** Keeps sending while held, as a keyboard's arrow does. */
  repeats?: boolean;
};

type ModDef = { mod: keyof ChordMods; label: string; name: string };

/**
 * Every mark a key shows, in one place, so relabelling the keys is one edit
 * here. A pair is the mark on a Mac desktop's key, then on any other's; a
 * letter, a typed symbol or an F-key shows itself and is not listed.
 */
export const KEY_LABELS = {
  ctrl: ["⌃", "Ctrl"],
  alt: ["⌥", "Alt"],
  shift: "⇧",
  cmd: "⌘",
  esc: "⎋",
  tab: "⇥",
  left: "←",
  down: "↓",
  up: "↑",
  right: "→",
  delete: "⌦",
  backspace: "⌫",
  space: "␣",
  // No mark for Insert reads as one: a keyboard prints the word, shortened.
  insert: "Ins",
  // U+FE0E asks for the plain mark: these have an emoji form, which iOS
  // draws as a coloured tile among the other keys' marks.
  enter: "↩︎",
  home: "↖︎",
  end: "↘︎",
  pageup: "⇞",
  pagedown: "⇟",
} as const satisfies Record<string, string | readonly [string, string]>;

/** The mark `id` shows, on a Mac's keys or another desktop's. */
function mark(id: keyof typeof KEY_LABELS, mac: boolean): string {
  const label: string | readonly [string, string] = KEY_LABELS[id];
  return typeof label === "string" ? label : label[mac ? 0 : 1];
}

/**
 * The modifiers by the marks printed on the desktop's own keys, in the order
 * a Mac's menus list them, each named in words for a screen reader. A Mac has
 * no Alt key, and only a Mac has Command.
 */
export function modifierNames(desktopIsMac: boolean): ModDef[] {
  const m = (mod: keyof ChordMods, name: string): ModDef => ({
    mod,
    label: mark(mod, desktopIsMac),
    name,
  });
  return desktopIsMac
    ? [
        m("ctrl", "Control"),
        m("alt", "Option"),
        m("shift", "Shift"),
        m("cmd", "Command"),
      ]
    : [m("ctrl", "Control"), m("alt", "Alt"), m("shift", "Shift")];
}

/** The characters shells take most and a phone's keyboard hides a page away. */
const SYMBOLS: { name: string; char: string }[] = [
  { name: "Vertical Bar", char: "|" },
  { name: "Slash", char: "/" },
  { name: "Hyphen", char: "-" },
  { name: "Tilde", char: "~" },
  { name: "Backtick", char: "`" },
  { name: "Backslash", char: "\\" },
];

type KeyGroup = {
  /** The group's name, as its button is read out. */
  title: string;
  /** What its button shows, where the name is too long for one line of them. */
  short?: string;
  keys: KeyDef[];
};

/**
 * The keys a terminal is driven with, by what they are for, each shown by the
 * mark a keyboard and a Mac's menus use for it. Return, Delete and the space
 * bar are on the phone's keyboard too, but a chord such as Command Delete
 * needs them here, where the modifier is held. Each group fits a phone's
 * room for keys without scrolling, so the named keys and the characters are
 * two groups: together they ran a row past it.
 */
function keyGroups(desktopIsMac: boolean): KeyGroup[] {
  const at = (id: keyof typeof KEY_LABELS) => mark(id, desktopIsMac);
  return [
    {
      title: "Key",
      keys: [
        { name: "Escape", label: at("esc"), key: "esc" },
        // One tap stops what runs: the chord used most, with nothing held.
        {
          name: "Control C",
          label: `${at("ctrl")}C`,
          key: "c",
          mods: { ctrl: true },
        },
        { name: "Tab", label: at("tab"), key: "tab" },
        {
          name: "Shift Tab",
          label: `${at("shift")}${at("tab")}`,
          key: "tab",
          mods: { shift: true },
        },
        { name: "Left", label: at("left"), key: "left", repeats: true },
        { name: "Down", label: at("down"), key: "down", repeats: true },
        { name: "Up", label: at("up"), key: "up", repeats: true },
        { name: "Right", label: at("right"), key: "right", repeats: true },
        {
          name: "Forward Delete",
          label: at("delete"),
          key: "delete",
          repeats: true,
        },
        { name: "Enter", label: at("enter"), key: "enter" },
        {
          name: "Backspace",
          label: at("backspace"),
          key: "backspace",
          repeats: true,
        },
        { name: "Space", label: at("space"), key: "space" },
      ],
    },
    {
      title: "Characters",
      short: "Chars",
      keys: [
        // The letters shells and agents take a modifier with. Any other goes
        // through "Type the key" and the phone's own keyboard.
        ...["c", "d", "z", "l", "r", "a", "e", "u", "w", "k"].map((c) => ({
          name: c.toUpperCase(),
          label: c.toUpperCase(),
          key: c,
        })),
        // Typed as the character, so a held modifier shapes it as on the
        // desktop.
        ...SYMBOLS.map((s) => ({ name: s.name, label: s.char, key: s.char })),
      ],
    },
    {
      title: "Move",
      keys: [
        { name: "Home", label: at("home"), key: "home" },
        { name: "End", label: at("end"), key: "end" },
        {
          name: "Page Up",
          label: at("pageup"),
          key: "pageup",
          repeats: true,
        },
        {
          name: "Page Down",
          label: at("pagedown"),
          key: "pagedown",
          repeats: true,
        },
        {
          name: "Control Home",
          label: `${at("ctrl")}${at("home")}`,
          key: "home",
          mods: { ctrl: true },
        },
        {
          name: "Control End",
          label: `${at("ctrl")}${at("end")}`,
          key: "end",
          mods: { ctrl: true },
        },
        { name: "Insert", label: at("insert"), key: "insert" },
      ],
    },
    {
      title: "Function",
      // The legend a keyboard prints for the key that brings these up.
      short: "Fn",
      keys: Array.from({ length: 12 }, (_, i) => ({
        name: `F${i + 1}`,
        label: `F${i + 1}`,
        key: `f${i + 1}`,
      })),
    },
  ];
}

/** "Control + C", in the order a keyboard is read. */
export function chordLabel(
  mods: ChordMods,
  key: string | null,
  desktopIsMac: boolean,
): string {
  const parts = modifierNames(desktopIsMac)
    .filter((m) => mods[m.mod])
    .map((m) => m.label);
  if (key !== null) parts.push(key);
  return parts.join(" + ");
}

/**
 * A named set of keys. Its heading is beside the keys, or only read out where
 * the control that opened the group already shows its name.
 */
function Group({
  title,
  heading,
  id,
  children,
}: {
  title: string;
  heading: "beside" | "read-only";
  id?: string;
  children: ReactNode;
}) {
  const headingId = useId();
  return (
    <section
      id={id}
      aria-labelledby={headingId}
      className="flex items-center gap-2"
    >
      <h3
        id={headingId}
        className={
          heading === "beside" ? "text-muted-foreground text-small" : "sr-only"
        }
      >
        {title}
      </h3>
      <div className="flex min-w-0 flex-1 flex-wrap gap-1.5">{children}</div>
    </section>
  );
}

/** The group open when the sheet first opens: the arrows and Escape. */
const FIRST_GROUP = "Key";
/** The group of actions that are not keys. */
const MORE = "More";

/**
 * Every key's box: the touch size at least, and as tall and wide as its mark
 * needs at any text size, so a mark is never cut and two keys never meet.
 */
const KEY_BOX = "h-auto min-h-(--touch-target) shrink-0 whitespace-nowrap";

/**
 * How a key's label is drawn. A mark is drawn in the font that has the
 * keyboard's marks (`font-keys`), at the section role's size rather than the
 * label's (the one place a key's label leaves its role): neither the code font nor the
 * interface font has ⌃ ⌥ ⇧ ⌘ ⎋ ⌦, and the fallback they take them from
 * draws some a fraction of a letter's height. ⇥ is drawn small by every font
 * the phone has, so it is an icon (`KeyMarks`). Letters, F-keys, Ins and the
 * typed symbols keep the code font, as a keyboard's own legends read, and a
 * code font draws ` | ~ apart from one another.
 */
function keyFace(label: string): string {
  return /^(?:[A-Z]|F\d{1,2}|Ins|[|/\-~`\\])$/.test(label)
    ? `${KEY_BOX} font-mono`
    : // No gap: a mark drawn as an icon sits beside the next as glyphs do.
      `${KEY_BOX} gap-0 font-keys text-section leading-none`;
}

/** The tab mark, which no font the phone falls back to draws full size. */
const TAB_MARK = "⇥";
/** The space bar's mark, which every font draws as a low dash. */
const SPACE_MARK = "␣";

/** ␣ at the size of the marks beside it: a bar's open bracket, drawn. */
function SpaceMark(): ReactNode {
  return (
    <svg
      data-key-mark="space"
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="size-[1.25em]"
    >
      <path d="M4 7v9h16V7" />
    </svg>
  );
}

/**
 * A key's label as drawn: its marks as text, but ⇥ and ␣ as icons sized by
 * the text, so they stand as large as ⇧ and the arrows at any text size. The
 * label itself stays the text, for the line that reads a chord back.
 */
function KeyMarks({ label }: { label: string }): ReactNode {
  const parts: ReactNode[] = [];
  let text = "";
  for (const ch of label) {
    if (ch !== TAB_MARK && ch !== SPACE_MARK) {
      text += ch;
      continue;
    }
    if (text !== "") parts.push(text);
    text = "";
    parts.push(
      ch === TAB_MARK ? (
        <HugeiconsIcon
          key={parts.length}
          icon={ArrowRightToLineIcon}
          data-key-mark="tab"
          aria-hidden="true"
          className="size-[1.25em]"
        />
      ) : (
        <SpaceMark key={parts.length} />
      ),
    );
  }
  if (parts.length === 0) return label;
  if (text !== "") parts.push(text);
  return <>{parts}</>;
}

/**
 * A button that acts on a finger's completed tap, not on the click iOS may
 * never send for it (`useTap`). For what needs no keyboard: a control that
 * focuses a field keeps its click, the one tap event iOS raises a keyboard
 * for.
 */
function TapButton({
  onTap,
  ...props
}: Omit<
  ComponentProps<typeof Button>,
  | "onClick"
  | "onPointerDown"
  | "onPointerMove"
  | "onPointerUp"
  | "onPointerCancel"
  | "onTouchEnd"
> & { onTap: () => void }) {
  const tap = useTap(onTap);
  return <Button {...props} {...tap} />;
}

/**
 * One key. With nothing held it sends on the press and, where a keyboard's
 * key would, keeps sending while held; with a modifier held it is picked.
 *
 * A held key sends only while a finger could still press it. A closing sheet
 * stays drawn through its exit animation, and a key on it is no key any more:
 * once `live` is false it sends nothing, and a repeat under way stops. So does
 * a repeat when a modifier is taken, the finger is taken by the system, or the
 * page is put away; none of those ends with a lift this key would see.
 */
function KeyButton({
  def,
  live,
  picked,
  picking,
  onSend,
  onPick,
}: {
  def: KeyDef;
  live: boolean;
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
  // Read by a repeat's timer, which may fire before an effect below has run.
  const sends = useRef(live && !picking);
  sends.current = live && !picking;
  const stop = () => {
    if (delay.current) clearTimeout(delay.current);
    if (every.current) clearInterval(every.current);
    delay.current = null;
    every.current = null;
  };
  const stopRef = useRef(stop);
  stopRef.current = stop;
  const tick = () => {
    if (sends.current) send.current();
    else stop();
  };
  useEffect(() => {
    // The app left, or its page hidden: no lift reaches this key after it.
    const put = () => stopRef.current();
    const hidden = () => {
      if (document.visibilityState === "hidden") put();
    };
    window.addEventListener("blur", put);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      put();
      window.removeEventListener("blur", put);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, []);
  useEffect(() => {
    if (!live || picking) stopRef.current();
  }, [live, picking]);
  const repeats = def.repeats === true && !picking;
  const tap = useTap(() => {
    if (!live) return;
    if (picking) onPick();
    else send.current();
  });
  return (
    <Button
      variant={picked ? "default" : "outline"}
      size="touch"
      className={keyFace(def.label)}
      data-testid={`terminal-key-${def.name}`}
      aria-label={labelInName(def.label, def.name)}
      aria-pressed={picking ? picked : undefined}
      onContextMenu={(e) => e.preventDefault()}
      onPointerDown={(e) => {
        if (!repeats) {
          tap.onPointerDown(e);
          return;
        }
        stop();
        // Its click follows, and must not send what the press did not.
        sentByPointer.current = true;
        if (!sends.current) return;
        send.current();
        delay.current = setTimeout(() => {
          delay.current = null;
          tick();
          if (sends.current) every.current = setInterval(tick, REPEAT_EVERY_MS);
        }, REPEAT_DELAY_MS);
      }}
      onPointerMove={tap.onPointerMove}
      onPointerUp={(e) => {
        stop();
        tap.onPointerUp(e);
      }}
      onPointerCancel={() => {
        stop();
        tap.onPointerCancel();
      }}
      onPointerLeave={stop}
      onTouchEnd={tap.onTouchEnd}
      onClick={(e) => {
        // A hold already sent what it sends; its click must not add one.
        if (sentByPointer.current) {
          sentByPointer.current = false;
          return;
        }
        tap.onClick(e);
      }}
    >
      <KeyMarks label={def.label} />
    </Button>
  );
}

/**
 * Whether `el`'s content runs past its top and its bottom edge as it is
 * scrolled now, kept current as it scrolls and as it or what it holds
 * resizes. `holds` names what it holds, so new content is watched too.
 */
function useScrolledPast(
  el: HTMLElement | null,
  holds: unknown,
): { above: boolean; below: boolean } {
  const [past, setPast] = useState({ above: false, below: false });
  // biome-ignore lint/correctness/useExhaustiveDependencies: `holds` is read by no line here; a change of it is new content to observe
  useEffect(() => {
    if (el === null) {
      setPast({ above: false, below: false });
      return;
    }
    const measure = () => {
      // A fraction of a px is rounding, not a row out of sight.
      const above = el.scrollTop > 1;
      const below = el.scrollHeight - el.clientHeight - el.scrollTop > 1;
      setPast((now) =>
        now.above === above && now.below === below ? now : { above, below },
      );
    };
    measure();
    el.addEventListener("scroll", measure, { passive: true });
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    for (const child of Array.from(el.children)) ro.observe(child);
    return () => {
      el.removeEventListener("scroll", measure);
      ro.disconnect();
    };
  }, [el, holds]);
  return past;
}

/** How far into the keys' room an edge they run past fades out. */
const FADE = "1.25rem";

/**
 * A mask that fades the keys out at each edge they run past, or none. A mask,
 * not a colour laid over them: the keys fade into whatever the sheet is drawn
 * in, and no fade through a clear colour draws a grey band.
 */
function keysFade(above: boolean, below: boolean): string | undefined {
  if (!above && !below) return undefined;
  const top = above ? `transparent, #000 ${FADE}` : "#000, #000";
  const bottom = below
    ? `#000 calc(100% - ${FADE}), transparent`
    : "#000, #000";
  return `linear-gradient(to bottom, ${top}, ${bottom})`;
}

/** The arrow at an edge the keys run past, on the sheet's own colour. */
function MoreKeys({
  edge,
  icon,
}: {
  edge: "above" | "below";
  icon: typeof ArrowDown01Icon;
}): ReactNode {
  return (
    <div
      data-keys-more-above={edge === "above" ? "" : undefined}
      data-keys-more-below={edge === "below" ? "" : undefined}
      aria-hidden="true"
      className={cn(
        // At the right end, where a row of keys laid from the left most
        // often has room to spare, so the arrow seldom covers a key.
        "pointer-events-none absolute inset-x-0 flex justify-end",
        edge === "above" ? "top-0" : "bottom-0",
      )}
    >
      <span className="flex size-6 items-center justify-center rounded-full border border-border bg-popover text-foreground">
        <HugeiconsIcon icon={icon} className="size-4" />
      </span>
    </div>
  );
}

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Read at each send: the program on screen decides how a key is encoded. */
  context: () => ChordContext;
  /** Command is offered only when the desktop says it is a Mac. */
  desktopIsMac: boolean;
  /**
   * Keys named as a Mac names them. True unless the desktop says it is not a
   * Mac: an older desktop cannot answer, and Hylla's desktop is a Mac first.
   */
  macKeyNames: boolean;
  onAction: (action: Exclude<ChordAction, { kind: "none" }>) => void;
  /** Modifiers held for the next key typed on the soft keyboard. */
  onArm: (mods: { ctrl: boolean; alt: boolean; shift: boolean }) => void;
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
 * moment it is tapped. With a modifier held, a key is picked and the
 * combination goes on Send, so it can be read before it is sent.
 *
 * A key is pressed to see what it does in the terminal, so the sheet never
 * covers it: it takes only the room one group of keys needs, one group open
 * at a time, and it folds down to one line while the terminal is scrolled.
 * It holds the page behind it no more than the phone's keyboard does: the
 * terminal still scrolls under a finger.
 */
export function TerminalKeySheet({
  open,
  onOpenChange,
  context,
  desktopIsMac,
  macKeyNames,
  onAction,
  onArm,
  onPaste,
  onCompose,
  onRedraw,
  onHeight,
}: Props) {
  const [mods, setMods] = useState<ChordMods>(NO_MODS);
  const [picked, setPicked] = useState<string | null>(null);
  const [folded, setFolded] = useState(false);
  // Kept across closing: the group last used is the one wanted next.
  const [openGroup, setOpenGroup] = useState<string | null>(FIRST_GROUP);
  const groupId = useId();
  // Radix mounts the sheet after this component's own first effect, so the
  // element is taken when it arrives rather than looked up once.
  const [content, setContent] = useState<HTMLElement | null>(null);
  const heightRef = useRef(onHeight);
  heightRef.current = onHeight;
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const past = useScrolledPast(scroller, openGroup);

  // A held modifier turns every key into a pick that only Send sends. Kept
  // past the sheet closing, the sheet opened later would take every tap as a
  // pick, so what is held goes with the sheet, however it closes, and again
  // as it opens: nothing pressed in between may carry into the open sheet. A
  // sheet opened again shows its keys, never the fold it was put away in.
  // Set as `open` changes, not after: the open sheet's first frame shows no
  // key held.
  const [openWas, setOpenWas] = useState(open);
  if (open !== openWas) {
    setOpenWas(open);
    setMods(NO_MODS);
    setPicked(null);
    setFolded(false);
  }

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

  const modDefs = modifierNames(macKeyNames).filter(
    (m) => m.mod !== "cmd" || desktopIsMac,
  );
  const groups = keyGroups(macKeyNames);
  const keys = groups.flatMap((g) => g.keys);
  const holding = modDefs.some((m) => mods[m.mod]);
  const def = keys.find((k) => k.name === picked) ?? null;
  const chordMods = def ? { ...mods, ...def.mods } : mods;
  const action = def ? chordAction(chordMods, def.key, context()) : null;
  const blocked = action?.kind === "none" ? action.why : null;
  const canSend = holding && action !== null && action.kind !== "none";
  // A Command chord is the Mac's own, never a typed key's.
  const canArm = holding && def === null && !mods.cmd;
  const chord = chordLabel(mods, def?.label ?? null, macKeyNames);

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
    // Not modal: a modal sheet holds the whole page, and the terminal it is
    // opened over could then not be scrolled.
    <Sheet open={open} onOpenChange={onOpenChange} modal={false}>
      <SheetContent
        ref={setContent}
        side="bottom"
        showCloseButton={false}
        // A finger on the terminal is reading or scrolling it, and the
        // terminal taking focus back is no word from the reader either:
        // neither puts the keys away. The keyboard coming back up does
        // (`TerminalKeyBar`).
        onInteractOutside={(e) => e.preventDefault()}
        // The terminal takes focus back itself, inside the closing tap; the
        // button under the sheet would not raise the keyboard.
        onCloseAutoFocus={(e) => e.preventDefault()}
        data-terminal-keys-sheet
        data-folded={folded ? "" : undefined}
        className="gap-0"
      >
        {/* The sheet clears the home bar and the notch itself; the keys' own
            margin is what that leaves short of the usual one
            (`globals.css`). */}
        <div
          data-keys-body
          className="flex min-h-0 flex-col gap-1.5 pt-2 pr-(--sheet-pad-right) pb-(--sheet-pad-bottom) pl-(--sheet-pad-left)"
        >
          {/* One line at any width: what is held, and Close and the fold's
            arrow at its end. The whole line folds the keys (DL-564); the
            held keys and Close on it keep their own presses. The title shows
            only folded, where it is all the line says. */}
          <FoldBar
            data-keys-head=""
            folded={folded}
            onToggle={() => setFolded((now) => !now)}
            what="keys"
            foldsTo="bottom"
            pressTestId="terminal-keys-fold"
            controls={
              <SheetClose asChild>
                <Button
                  data-keys-close
                  variant="outline"
                  size="touch"
                  className="px-2"
                >
                  Close
                </Button>
              </SheetClose>
            }
            // Tighter than a bar's usual spacing, so four held keys, Close
            // and the arrow share a 390 pt phone's line. The arrow's own box
            // keeps room round its mark, so Close never seems to touch it.
            className="shrink-0 gap-x-2 gap-y-2 [&_[data-fold-controls]]:mr-1.5"
          >
            {/* Folded, the title is the line's words. Open, it is only read
                out, and sits off the line: the bar lays out every item it
                holds, so a title kept there to be heard still took a gap the
                held keys need. */}
            {folded ? <SheetTitle>Keys</SheetTitle> : null}
            {folded ? (
              // In words beside the marks: ⌃ alone reads as the fold's arrow.
              holding ? (
                <span className="min-w-0 truncate text-body">
                  <span data-key-marks className="font-keys">
                    <KeyMarks label={chord} />
                  </span>{" "}
                  held
                </span>
              ) : null
            ) : (
              // No width of its own to claim: the line keeps Close and the
              // arrow beside the held keys, which wrap among themselves
              // first. Close on a line of its own took a row of keys.
              <div data-keys-hold className="min-w-0 flex-1 basis-0">
                <Group title="Hold" heading="beside">
                  {modDefs.map((m) => (
                    <TapButton
                      key={m.mod}
                      variant={mods[m.mod] ? "default" : "outline"}
                      size="touch"
                      className={keyFace(m.label)}
                      data-testid={`terminal-key-${m.name}`}
                      aria-label={labelInName(m.label, m.name)}
                      aria-pressed={mods[m.mod]}
                      onTap={() =>
                        setMods((now) => ({ ...now, [m.mod]: !now[m.mod] }))
                      }
                    >
                      {m.label}
                    </TapButton>
                  ))}
                </Group>
              </div>
            )}
          </FoldBar>
          {folded ? null : <SheetTitle className="sr-only">Keys</SheetTitle>}
          <SheetDescription className="sr-only">
            Send a key or a key combination to the terminal.
          </SheetDescription>

          {folded ? null : (
            <>
              {/* The open group's keys. On a zoomed phone they can outgrow
                the room the sheet takes; they scroll here, so the lines
                above and below never leave the screen. */}
              {openGroup === null ? null : (
                <div
                  data-keys-room
                  // Never less than one row of keys, however little room.
                  className="relative flex min-h-(--touch-target) flex-1 flex-col"
                >
                  <div
                    ref={setScroller}
                    data-testid="terminal-keys-scroller"
                    className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain"
                    style={{
                      maskImage: keysFade(past.above, past.below),
                      WebkitMaskImage: keysFade(past.above, past.below),
                    }}
                  >
                    {groups
                      .filter((g) => g.title === openGroup)
                      .map((g) => (
                        <Group
                          key={g.title}
                          id={groupId}
                          title={g.title}
                          heading="read-only"
                        >
                          {g.keys.map((k) => (
                            <KeyButton
                              key={k.name}
                              def={k}
                              live={open}
                              picking={holding}
                              picked={holding && picked === k.name}
                              onSend={() => sendNow(k)}
                              onPick={() =>
                                setPicked((now) =>
                                  now === k.name ? null : k.name,
                                )
                              }
                            />
                          ))}
                        </Group>
                      ))}
                    {openGroup === MORE ? (
                      <Group id={groupId} title={MORE} heading="read-only">
                        <TapButton
                          variant="outline"
                          size="touch"
                          className={KEY_BOX}
                          onTap={() => {
                            onPaste();
                            close();
                          }}
                        >
                          Paste
                        </TapButton>
                        <Button
                          variant="outline"
                          size="touch"
                          className={KEY_BOX}
                          onClick={onCompose}
                        >
                          Compose
                        </Button>
                        <TapButton
                          variant="outline"
                          size="touch"
                          className={KEY_BOX}
                          title="Repaint the screen"
                          onTap={onRedraw}
                        >
                          Redraw
                        </TapButton>
                      </Group>
                    ) : null}
                  </div>
                  {/* A row scrolled out of sight must never read as keys that
                    are not there: the keys fade out at each edge they run
                    past (the scroller's mask), and an arrow there points on.
                    Drawn over the keys, never taking their presses. */}
                  {past.above ? (
                    <MoreKeys edge="above" icon={ArrowUp01Icon} />
                  ) : null}
                  {past.below ? (
                    <MoreKeys edge="below" icon={ArrowDown01Icon} />
                  ) : null}
                </div>
              )}

              {/* Under the keys they open, and above the line that sends:
                the sheet stands on the screen's bottom edge, so a group of
                another height moves what is above these and never these. */}
              <fieldset
                data-keys-groups
                className="flex min-w-0 shrink-0 flex-wrap gap-1"
              >
                <legend className="sr-only">Key groups</legend>
                {[...groups, { title: MORE, short: undefined }].map((g) => {
                  const title = g.title;
                  const shown = openGroup === title;
                  return (
                    <FoldToggle
                      key={title}
                      // The full name is in the button's name all the same.
                      label={g.short ?? title}
                      folded={!shown}
                      onToggle={() =>
                        setOpenGroup((now) => (now === title ? null : title))
                      }
                      what={`${title} keys`}
                      foldsTo="bottom"
                      // Which group is open is read out (the arrow's own
                      // aria-expanded), and drawn filled.
                      aria-controls={shown ? groupId : undefined}
                      data-testid={`terminal-keys-group-${title}`}
                      // Snug round the word and arrow, so all five share one
                      // line on a 390 pt phone at iOS Text Size XL.
                      className="gap-0.5 px-1"
                    />
                  );
                })}
              </fieldset>

              <div data-keys-foot className="flex shrink-0 flex-col gap-1">
                <p
                  role="status"
                  data-testid="chord-preview"
                  // One line of one height, whatever it says: a taller line, or a
                  // second one, moves every key above it. The height is the text's
                  // own line, never px: the font size setting moves rem sizes
                  // (`globals.css`), and a px line cut the letters at its largest.
                  className="h-lh truncate text-body"
                >
                  {!holding ? (
                    "Tap a key to send it."
                  ) : def === null ? (
                    <>
                      <span data-key-marks className="font-keys">
                        {chord}
                      </span>{" "}
                      + … Pick a key.
                    </>
                  ) : (
                    <span data-key-marks className="font-keys">
                      <KeyMarks label={chord} />
                    </span>
                  )}
                </p>
                {/* Every line and button below keeps its place whether or not it
              has anything to say: the sheet is anchored at the bottom, so a
              row appearing here would move every key above it from under
              the finger that just picked Ctrl. */}
                <p
                  role={holding && blocked ? "alert" : undefined}
                  data-tone={holding && blocked ? "error" : undefined}
                  className="h-lh text-destructive text-small"
                >
                  {holding && blocked ? blocked : null}
                </p>
                <div className="flex flex-wrap gap-1.5">
                  <TapButton
                    size="touch"
                    className="min-w-14 flex-1"
                    disabled={!canSend}
                    onTap={() => {
                      if (action === null || action.kind === "none") return;
                      onAction(action);
                      reset();
                      close();
                    }}
                  >
                    Send
                  </TapButton>
                  <Button
                    variant="outline"
                    size="touch"
                    disabled={!canArm}
                    title="Hold these for the next key typed on the keyboard"
                    onClick={() => {
                      onArm({
                        ctrl: mods.ctrl,
                        alt: mods.alt,
                        shift: mods.shift,
                      });
                      reset();
                      close();
                    }}
                  >
                    Type the key
                  </Button>
                  <TapButton
                    variant="ghost"
                    size="touch"
                    disabled={!holding}
                    onTap={reset}
                  >
                    Clear
                  </TapButton>
                </div>
              </div>
            </>
          )}
        </div>
      </SheetContent>
    </Sheet>
  );
}
