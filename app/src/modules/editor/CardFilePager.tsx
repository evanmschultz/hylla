/**
 * A card's file on the phone, open where every file opens (DL-456, DL-664),
 * truly full screen (DL-677):
 *
 * - the file fills the whole screen, edge to edge, as in Photos or Files;
 *   nothing frames it and nothing takes room from it;
 * - a single tap shows or hides the controls, which float over the file:
 *   Back, the file's name, Find, Mark up, and the way through the card's
 *   files with "N of M" (DL-662). A double tap zooms instead;
 * - a sideways swipe opens the card's next or previous file in the order the
 *   card lists them; a zoomed file pans first (`fileSwipe.ts`);
 * - the back arrow, the back swipe from the left edge, and a swipe back from
 *   the first file all return to the card, which kept its place;
 * - "Mark up" opens Apple's markup on a picture or a PDF (DL-577), and the
 *   person is back on this file after;
 * - Find searches the file's words, where it has any (DL-677 item 5);
 * - a code or text file opens to be read, so taps and swipes are the
 *   viewer's; Edit makes it a field to type in, and Done ends that.
 *
 * Hidden controls stay in the page for a screen reader and the keyboard:
 * focus on one shows them all.
 *
 * Drawn only for a file its card opened on the phone (`LinkedFile.card`);
 * any other file is shown as it is.
 */

import { BackArrow } from "@/components/ui/back-arrow";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { BELOW_EVERY_SCREEN, goBack, useBack } from "@/lib/back";
import { cn } from "@/lib/utils";
import { trackFileSwipe } from "@/mobile/fileSwipe";
import { trackTap } from "@/mobile/tapToggle";
import ArrowLeft01Icon from "@hugeicons/core-free-icons/ArrowLeft01Icon";
import ArrowRight01Icon from "@hugeicons/core-free-icons/ArrowRight01Icon";
import Search01Icon from "@hugeicons/core-free-icons/Search01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type CSSProperties,
  type ReactElement,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { FindBar } from "./FindBar";
import { ImageFullScreenOffered } from "./ImageView";
import { CardFileHome } from "./lib/cardFileHome";
import {
  CardFileFull,
  type CardFileView,
  FIND_ROOM_VAR,
  type FileFinder,
} from "./lib/cardFileView";
import { askForCard, type CardFiles, useLinkedFile } from "./lib/linkedFiles";

/**
 * @param active the file is the one on show
 */
export function CardFilePager({
  path,
  active,
  children,
}: {
  path: string;
  active: boolean;
  children: ReactNode;
}): ReactNode {
  const linked = useLinkedFile(path);
  if (linked?.card !== undefined) {
    return (
      <Pager card={linked.card} active={active}>
        {children}
      </Pager>
    );
  }
  if (linked?.attachment !== undefined) {
    return (
      <CardGone
        name={linked.attachment.file_name}
        cardId={linked.cardId}
        active={active}
      >
        {children}
      </CardGone>
    );
  }
  return children;
}

/**
 * Back from a card's file with nothing before it, as after a relaunch: the
 * board, where its card is open again. Under every other step back, the tab
 * trail's too, so back goes to the screen before when there is one.
 */
function useHomeBack(active: boolean): void {
  const home = useContext(CardFileHome);
  useBack(() => home?.(), active && home !== null, BELOW_EVERY_SCREEN - 1);
}

/**
 * The file over the whole screen, and its controls over the file. Shared by
 * a file turned through its card's files and one whose card is closed.
 */
function FullScreenFile({
  label,
  testId,
  active,
  title,
  actions,
  status,
  busy,
  nav,
  onBody,
  children,
}: {
  /** What the screen is named for a screen reader. */
  label: string;
  testId: string;
  active: boolean;
  /** The name in the top bar: the file shown, or being turned to. */
  title: string;
  /** Controls after the name: Mark up, and the sign a turn waits. */
  actions?: ReactNode;
  /** What the card says about a markup under way. */
  status?: ReactNode;
  /** A turn to another file waits on the desktop. */
  busy?: boolean;
  /** The bottom bar, given where the file's own controls go. */
  nav?: (slot: ReactNode) => ReactNode;
  /** The element the file fills, for the swipe between files. */
  onBody?: (el: HTMLElement | null) => void;
  children: ReactNode;
}): ReactElement {
  const [shown, setShown] = useState(false);
  const [finding, setFinding] = useState(false);
  const [finder, setFinder] = useState<FileFinder | null>(null);
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const [body, setBody] = useState<HTMLElement | null>(null);
  const [editable, setEditable] = useState(false);
  const [editing, setEditing] = useState(false);
  const view = useMemo<CardFileView>(
    () => ({ slot, setFinder, editing: editable && editing, setEditable }),
    [slot, editable, editing],
  );
  const findButton = useRef<HTMLButtonElement>(null);
  // Stable, so the element is handed over once, not on every render.
  const told = useRef(onBody);
  told.current = onBody;
  const attachBody = useCallback((el: HTMLDivElement | null) => {
    setBody(el);
    told.current?.(el);
  }, []);

  useEffect(() => {
    if (body === null) return;
    return trackTap(body, () => setShown((was) => !was));
  }, [body]);
  // Leaving the file closes Find, and its marks go with it; the file comes
  // back to be read, never still open for typing.
  useEffect(() => {
    if (active) return;
    setFinding(false);
    setEditing(false);
  }, [active]);
  // Another file shown here opens to be read too.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs for each file named, which is what changes the file
  useEffect(() => setEditing(false), [title]);

  // Find takes the bottom bar's place, as Find on a page does in Safari, and
  // the top bar steps aside: a hit near the top of the file is never under
  // the controls, and the count stays in view. While editing, a tap places
  // the caret: the controls stay, so Done is always in reach.
  const editingNow = editable && editing;
  const visible = shown || finding || editingNow;
  const bar = (on: boolean) =>
    cn(
      "absolute inset-x-0 z-10 bg-background/90 backdrop-blur-sm motion-safe:transition-opacity motion-safe:duration-150",
      on
        ? "opacity-100"
        : // Shown for focus the keyboard moved, never for focus a tap left
          // behind: a finger that turned the file with Next has the bar
          // follow its taps.
          "pointer-events-none opacity-0 has-[:focus-visible]:pointer-events-auto has-[:focus-visible]:opacity-100",
    );
  const closeFind = () => {
    setFinding(false);
    findButton.current?.focus();
  };
  // While Find is open its bar floats over the bottom of the file, so the
  // file is told how tall it is (`FIND_ROOM_VAR`): each view leaves that much
  // room under its last line and keeps a hit above it, so a hit on the last
  // line is never under the bar.
  const bottom = useRef<HTMLDivElement>(null);
  const [findRoom, setFindRoom] = useState(0);
  useLayoutEffect(() => {
    const el = bottom.current;
    if (!finding || el === null) {
      setFindRoom(0);
      return;
    }
    const measure = () => setFindRoom(el.getBoundingClientRect().height);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [finding]);
  const slotHost = (
    <div ref={setSlot} className="flex items-center justify-center" />
  );

  return (
    <section
      aria-label={label}
      data-testid={testId}
      // The phone's tab bar steps aside for it on a short screen.
      data-card-file-shown={active ? "" : undefined}
      data-controls={visible ? "shown" : "hidden"}
      // The whole screen, the app's own bars included, as Photos takes it;
      // with the keyboard up, the part above the keyboard.
      className="fixed inset-x-0 top-[var(--vv-top,0px)] z-40 h-[var(--vv-height,100dvh)] overflow-hidden bg-background"
      style={{ [FIND_ROOM_VAR]: `${findRoom}px` } as CSSProperties}
    >
      <div
        ref={attachBody}
        data-testid="card-file-body"
        aria-busy={busy || undefined}
        className="absolute inset-0"
      >
        {/* The file already has the whole screen here. */}
        <ImageFullScreenOffered.Provider value={false}>
          <CardFileFull.Provider value={view}>{children}</CardFileFull.Provider>
        </ImageFullScreenOffered.Provider>
      </div>
      <div
        data-testid="card-file-controls"
        className={cn(
          bar((shown || editingNow) && !finding),
          "top-0 border-b border-border/60",
        )}
        style={{ paddingTop: "var(--safe-top, 0px)" }}
      >
        <div className="flex min-h-11 items-center gap-2 px-2">
          <BackArrow onBack={() => goBack()} className="ml-0" />
          <h2 className="min-w-0 flex-1 truncate text-section">{title}</h2>
          {actions}
          {/* Edit, then Done, as on an iPhone's own screens: one press each
              way, named for what it does now. */}
          {editable && (
            <Button
              type="button"
              variant={editingNow ? "default" : "outline"}
              size="touch"
              aria-label={
                editingNow ? `Done editing ${title}` : `Edit ${title}`
              }
              onClick={() => setEditing((was) => !was)}
            >
              {editingNow ? "Done" : "Edit"}
            </Button>
          )}
          {finder !== null && (
            <Button
              ref={findButton}
              type="button"
              variant="outline"
              size="icon-touch"
              aria-label="Find in this file"
              aria-expanded={finding}
              onClick={() => setFinding((was) => !was)}
            >
              <HugeiconsIcon icon={Search01Icon} strokeWidth={2} />
            </Button>
          )}
        </div>
      </div>
      {/* What the card says about a markup under way is never hidden with the
          controls: a problem with it must be seen. Under the top bar, so the
          two never cover each other. */}
      <div
        data-testid="card-file-status"
        className="pointer-events-none absolute inset-x-0 z-10 px-2 [&>*]:pointer-events-auto"
        style={{ top: "calc(var(--safe-top, 0px) + 2.75rem)" }}
      >
        {status}
      </div>
      <div
        ref={bottom}
        data-testid="card-file-bottom"
        className={cn(bar(visible), "bottom-0 border-t border-border/60")}
        style={{ paddingBottom: "var(--safe-bottom, 0px)" }}
      >
        {finding && finder !== null && (
          <div className="pt-2">
            <FindBar finder={finder} onClose={closeFind} />
          </div>
        )}
        {/* Kept while Find is open, only hidden: the file's own controls
            live in it, and come back as they were. */}
        <div hidden={finding}>
          {nav === undefined ? slotHost : nav(slotHost)}
        </div>
      </div>
    </section>
  );
}

/**
 * A card's file whose card is closed, or not open since a relaunch: shown as
 * it is, with its name and a way back, and nothing to turn through.
 */
function CardGone({
  name,
  cardId,
  active,
  children,
}: {
  name: string;
  cardId: string | undefined;
  active: boolean;
  children: ReactNode;
}): ReactElement {
  useHomeBack(active);
  // Its card, opened again by the board, links this file to it once more:
  // the way through its files and Mark up come back, and back is the card.
  useEffect(() => {
    if (active && cardId !== undefined) askForCard(cardId);
  }, [active, cardId]);
  return (
    <FullScreenFile
      label={name}
      testId="card-file-alone"
      active={active}
      title={name}
    >
      {children}
    </FullScreenFile>
  );
}

function Pager({
  card,
  active,
  children,
}: {
  card: CardFiles;
  active: boolean;
  children: ReactNode;
}): ReactElement {
  useHomeBack(active);
  const [body, setBody] = useState<HTMLElement | null>(null);
  const nav = useRef<HTMLElement>(null);
  // The turn that opened this file brings focus here once, as it shows; a
  // turn that never opened a file carried nothing anywhere. Each open links
  // the file afresh, so a later turn here is owed focus again.
  const focused = useRef<CardFiles | null>(null);
  useEffect(() => {
    const label = card.focus;
    if (!active || label === undefined || focused.current === card) return;
    focused.current = card;
    nav.current
      ?.querySelector<HTMLElement>(`[aria-label="${label}"]`)
      ?.focus({ preventScroll: true });
  }, [active, card]);
  const { attachment, markUp, status } = card;
  const listed = card.files.findIndex(
    (f) => f.attachment_id === attachment.attachment_id,
  );
  const files = listed === -1 ? [attachment] : card.files;
  const at = Math.max(0, listed);
  // The file a turn under way is going to: a turn waits on the desktop, and
  // a swipe meanwhile is a step on from there, never a second step to the
  // same file, so each swipe turns exactly one file.
  const [turning, setTurning] = useState<{ to: number; turn: number } | null>(
    null,
  );
  // Read by a swipe before React has drawn the last one's turn.
  const going = useRef(turning);
  going.current = turning;
  const turns = useRef(0);
  const from = turning?.to ?? at;
  const shown = files[from] ?? attachment;
  const name = attachment.file_name;
  const first = from === 0;
  const last = from >= files.length - 1;

  // Back from the first file is back to the card: every file turned to took
  // the place of the one before, so the step back is the card's. Not while a
  // turn is under way: that file would open over the card after.
  const go = (step: 1 | -1, el: HTMLElement, focus?: string): void => {
    const index = (going.current?.to ?? at) + step;
    const to = files[index];
    if (to === undefined) {
      if (step === -1 && going.current === null) goBack();
      return;
    }
    const opening =
      focus === undefined ? card.open(to, el) : card.open(to, el, focus);
    if (!(opening instanceof Promise)) return;
    turns.current += 1;
    const turn = { to: index, turn: turns.current };
    going.current = turn;
    setTurning(turn);
    const over = () => {
      if (going.current === turn) going.current = null;
      setTurning((now) => (now === turn ? null : now));
    };
    opening.then(over, over);
  };
  // Hidden while a turn waits, by back or anything else that leaves the
  // file: the turn ends, so its late answer opens nothing over where the
  // person went. A turn that opened its file is already over by then.
  const stop = useRef(card.stop);
  stop.current = card.stop;
  useEffect(() => {
    if (active || going.current === null) return;
    going.current = null;
    setTurning(null);
    stop.current();
  }, [active]);
  // The latest, so the swipe is installed once per view.
  const latest = useRef(go);
  latest.current = go;
  useEffect(() => {
    if (body === null) return;
    return trackFileSwipe(body, (step) => latest.current(step, body));
  }, [body]);

  const control = "aria-disabled:opacity-50";
  return (
    <FullScreenFile
      label={name}
      testId="card-file-pager"
      active={active}
      // The file turned to is named at once, while the desktop answers; the
      // sign beside it says the file under the bar is not it yet.
      title={shown.file_name}
      busy={turning !== null}
      onBody={setBody}
      status={status?.()}
      actions={
        <>
          {turning !== null && (
            <span className="flex size-11 shrink-0 items-center justify-center">
              <Spinner
                data-testid="card-file-opening"
                role="img"
                aria-label={`Opening ${shown.file_name}`}
                // Still there for reduced motion, only not turning.
                className="size-5 text-muted-foreground motion-reduce:animate-none"
              />
            </span>
          )}
          {/* Mark up acts on the file under the bar, so not while the bar
              names another. */}
          {markUp !== undefined && turning === null && (
            <Button
              type="button"
              variant="outline"
              size="touch"
              aria-label={`Mark up ${name}`}
              onClick={markUp}
            >
              Mark up
            </Button>
          )}
        </>
      }
      nav={(slot) => (
        <nav
          ref={nav}
          aria-label="Card files"
          className="flex min-h-11 items-center justify-between gap-2 px-2 py-1"
        >
          {/* aria-disabled, not disabled, at an end: a disabled control drops
              keyboard focus to the page. */}
          <Button
            type="button"
            variant="outline"
            size="touch"
            aria-label="Previous file"
            aria-disabled={first || undefined}
            className={control}
            onClick={(e) => {
              if (!first) go(-1, e.currentTarget, "Previous file");
            }}
          >
            <HugeiconsIcon icon={ArrowLeft01Icon} strokeWidth={2} />
            {/* Its arrow alone on one short bar; named "Previous file" still. */}
            <span className="short:hidden">Previous</span>
          </Button>
          <div className="flex min-w-0 flex-col items-center gap-1">
            <p
              data-testid="card-file-position"
              aria-live="polite"
              aria-atomic="true"
              className="text-label tabular-nums"
            >
              <span className="sr-only">{`${shown.file_name}, `}</span>
              {`${from + 1} of ${files.length}`}
            </p>
            {slot}
          </div>
          <Button
            type="button"
            variant="outline"
            size="touch"
            aria-label="Next file"
            aria-disabled={last || undefined}
            className={control}
            onClick={(e) => {
              if (!last) go(1, e.currentTarget, "Next file");
            }}
          >
            <span className="short:hidden">Next</span>
            <HugeiconsIcon icon={ArrowRight01Icon} strokeWidth={2} />
          </Button>
        </nav>
      )}
    >
      {children}
    </FullScreenFile>
  );
}
