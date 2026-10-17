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
import { goBack } from "@/lib/back";
import { trackFileSwipe } from "@/mobile/fileSwipe";
import { ArrowLeft01Icon, ArrowRight01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactElement,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";
import { ImageFullScreenOffered } from "./ImageView";
import { type CardFiles, useLinkedFile } from "./lib/linkedFiles";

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
  const card = useLinkedFile(path)?.card;
  if (card === undefined) return children;
  return (
    <Pager card={card} active={active}>
      {children}
    </Pager>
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
  const name = attachment.file_name;
  const first = at === 0;
  const last = at >= files.length - 1;

  // Back from the first file is back to the card: every file turned to took
  // the place of the one before, so the step back is the card's.
  const go = (step: 1 | -1, from: HTMLElement, focus?: string): void => {
    const to = files[at + step];
    if (to === undefined) {
      if (step === -1) goBack();
    } else if (focus === undefined) card.open(to, from);
    else card.open(to, from, focus);
  };
  // The latest, so the swipe is installed once per view.
  const latest = useRef(go);
  latest.current = go;
  useEffect(() => {
    if (body === null) return;
    return trackFileSwipe(body, (step) => latest.current(step, body));
  }, [body]);

  const control = "aria-disabled:opacity-50";
  return (
    <section
      aria-label={name}
      data-testid="card-file-pager"
      className="flex h-full min-h-0 flex-col"
    >
      <div className="flex min-h-11 shrink-0 items-center gap-2 pb-1">
        <BackArrow onBack={() => goBack()} className="ml-0" />
        <h2 className="min-w-0 flex-1 truncate text-section">{name}</h2>
        {markUp !== undefined && (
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
      <div
        ref={setBody}
        data-testid="card-file-body"
        className="relative min-h-0 flex-1"
      >
        {/* The file already has the whole screen here. */}
        <ImageFullScreenOffered.Provider value={false}>
          {children}
        </ImageFullScreenOffered.Provider>
      </div>
      <nav
        ref={nav}
        aria-label="Card files"
        className="flex min-h-11 shrink-0 items-center justify-between gap-2 pt-1"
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
          Previous
        </Button>
        <p
          data-testid="card-file-position"
          aria-live="polite"
          aria-atomic="true"
          className="text-label tabular-nums"
        >
          <span className="sr-only">{`${name}, `}</span>
          {`${at + 1} of ${files.length}`}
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
          Next
          <HugeiconsIcon icon={ArrowRight01Icon} strokeWidth={2} />
        </Button>
      </nav>
    </section>
  );
}
