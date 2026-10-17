/**
 * A card's file, open where every file opens (DL-456), with the way through
 * the card's other files around it on the phone (DL-662, DL-664):
 *
 * - a sideways swipe, or Previous and Next, opens the card's next or
 *   previous file in the order the card lists them, saying "N of M"; a
 *   zoomed file pans first (`fileSwipe.ts`);
 * - the back arrow, the back swipe from the left edge, and a swipe back from
 *   the first file all return to the card, which kept its place;
 * - "Mark up" opens Apple's markup on a picture or a PDF (DL-577), and the
 *   person is back on this file after;
 * - a picture offers no Full screen of its own: it already has the screen.
 *
 * Drawn only for a file its card opened on the phone (`LinkedFile.card`);
 * any other file is shown as it is.
 */

import { BackArrow } from "@/components/ui/back-arrow";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { BELOW_EVERY_SCREEN, goBack, useBack } from "@/lib/back";
import { trackFileSwipe } from "@/mobile/fileSwipe";
import { ArrowLeft01Icon, ArrowRight01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactElement,
  type ReactNode,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { ImageFullScreenOffered } from "./ImageView";
import { CardFileHome } from "./lib/cardFileHome";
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
    <section
      aria-label={name}
      data-testid="card-file-alone"
      // The phone's tab bar steps aside for it on a short screen.
      data-card-file-shown={active ? "" : undefined}
      className="flex h-full min-h-0 flex-col"
    >
      <div className="flex min-h-11 shrink-0 items-center gap-2 pb-1">
        <BackArrow onBack={() => goBack()} className="ml-0" />
        <h2 className="min-w-0 flex-1 truncate text-section">{name}</h2>
      </div>
      <div className="relative min-h-0 flex-1">
        <ImageFullScreenOffered.Provider value={false}>
          {children}
        </ImageFullScreenOffered.Provider>
      </div>
    </section>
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
    // On its side the phone is short: the way through the files joins the
    // name's bar, one bar over the file, so the file keeps the height.
    <section
      aria-label={name}
      data-testid="card-file-pager"
      // The phone's tab bar steps aside for it on a short screen.
      data-card-file-shown={active ? "" : undefined}
      className="grid h-full min-h-0 grid-cols-[minmax(0,1fr)] grid-rows-[auto_minmax(0,1fr)_auto] short:grid-cols-[minmax(0,1fr)_auto] short:grid-rows-[auto_minmax(0,1fr)]"
    >
      <div className="min-w-0 short:col-start-1 short:row-start-1">
        <div className="flex min-h-11 items-center gap-2 pb-1">
          <BackArrow onBack={() => goBack()} className="ml-0" />
          {/* The file turned to is named at once, while the desktop answers;
              the sign beside it says the file under the bar is not it yet. */}
          <h2 className="min-w-0 flex-1 truncate text-section">
            {shown.file_name}
          </h2>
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
        </div>
        {status?.()}
      </div>
      <div
        ref={setBody}
        data-testid="card-file-body"
        aria-busy={turning !== null || undefined}
        className="relative min-h-0 short:col-span-2 short:row-start-2"
      >
        {/* The file already has the whole screen here. */}
        <ImageFullScreenOffered.Provider value={false}>
          {children}
        </ImageFullScreenOffered.Provider>
      </div>
      <nav
        ref={nav}
        aria-label="Card files"
        className="flex min-h-11 items-center justify-between gap-2 pt-1 short:col-start-2 short:row-start-1 short:justify-end short:pt-0 short:pb-1 short:pl-2"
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
        <p
          data-testid="card-file-position"
          aria-live="polite"
          aria-atomic="true"
          className="text-label tabular-nums"
        >
          <span className="sr-only">{`${shown.file_name}, `}</span>
          {`${from + 1} of ${files.length}`}
        </p>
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
    </section>
  );
}
