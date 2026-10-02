/**
 * "Trust this file?" — asked before Hylla opens a linked file to show it.
 *
 * A file can carry content that attacks the program that opens it, and Hylla
 * does not sandbox its viewers, so the person decides first. The desktop
 * holds the file's bytes back until they say yes; this is only how the
 * question is put, on the desktop and the phone alike.
 *
 * It renders the parts of a dialog, not a dialog: the file viewer hosts it,
 * so "Trust and open" turns the same window into the file.
 *
 * Two answers, both remembered for that file: "Trust and open" and "Don't
 * open". Escape and the close button are neither: they leave the file
 * undecided, so the next open asks again.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button, focusWithRing } from "@/components/ui/button";
import {
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { AttachmentTrust } from "@/lib/hylla";
import { REPO_ADDRESS } from "@/lib/repository";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { ArrowRight01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactElement,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

/** How Hylla would show the file, which decides what the explanation says. */
export type FileViewerKind = "pdf" | "image" | "text";

const TYPE_WORD: Record<FileViewerKind, string> = {
  pdf: "PDF",
  image: "Image",
  text: "Text",
};

const OPENS_WITH: Record<FileViewerKind, string> = {
  pdf: "Hylla opens this file inside the app, with pdf.js, its PDF viewer.",
  image: "Hylla opens this file inside the app, with its image viewer.",
  text: "Hylla shows this file inside the app, as plain text.",
};

/** Said under the title: why the question is being asked now. */
export function askedBecause(state: AttachmentTrust["state"]): string {
  switch (state) {
    case "changed":
      return "This file changed since you last decided. So Hylla asks again.";
    case "denied":
      return "You chose not to open this file. You can change that here.";
    default:
      return "Hylla has not opened this file before.";
  }
}

/** Where the file hangs, in words: the card, or a comment on the card. */
export function attachedTo(trust: AttachmentTrust): string {
  const card =
    trust.card_title === undefined
      ? "a card"
      : `the card “${trust.card_title}”`;
  return trust.attached_to === "card"
    ? card
    : `${/^[aeiou]/.test(trust.attached_to) ? "an" : "a"} ${trust.attached_to} on ${card}`;
}

function Fact({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}): ReactElement {
  return (
    <div className="flex flex-col gap-0.5">
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="min-w-0 break-words">{children}</dd>
    </div>
  );
}

/** What Hylla knows about the file. Nothing is cut short: the person decides on all of it. */
export function FileTrustFacts({
  trust,
  kind,
  sizeLabel,
  pinned = false,
}: {
  trust: AttachmentTrust;
  kind: FileViewerKind;
  sizeLabel: string;
  /** Hold which file, and where it is, in view while the rest scrolls. */
  pinned?: boolean;
}): ReactElement {
  return (
    // No box of its own: a pinned child stays only while its parent's box is
    // in view, so the pinned facts must be children of the part that scrolls.
    <div data-testid="file-trust-facts" className="contents">
      {/* Which file, and where it is, are what the answer is about: with the
          reasons open they stay in view while the reasons scroll under them.
          The padding keeps what scrolls under them off their last line. It is
          there held or not, and the list below gives it back: whether to hold
          them is decided from their height, so holding must not change it. */}
      <dl
        data-testid="file-trust-pinned"
        data-pinned={pinned ? "" : undefined}
        className="flex flex-col gap-2 bg-popover pb-2 data-[pinned]:sticky data-[pinned]:top-0 data-[pinned]:z-10"
      >
        <Fact label="File">{trust.file_name}</Fact>
        <Fact label="Where it is">
          <code
            data-testid="file-trust-path"
            className="block rounded-md bg-muted px-2 py-1 font-mono text-xs break-all"
          >
            {trust.path}
          </code>
        </Fact>
      </dl>
      <dl className="-mt-2 flex flex-col gap-2">
        <Fact label="Size and type">
          {`${sizeLabel} · ${TYPE_WORD[kind]} (${trust.media_type})`}
        </Fact>
        <Fact label="Attached by">{trust.attached_by}</Fact>
        <Fact label="Attached to">{attachedTo(trust)}</Fact>
      </dl>
    </div>
  );
}

/** How the open reasons sit with the facts above them. */
type WhyPlace = "closed" | "under-facts" | "alone";

/**
 * Where open reasons go. Under the facts, held in view, where the part that
 * scrolls still shows the reasons' heading and a line of them beneath the
 * facts; the rest scroll through that. On a screen too short even for that,
 * the facts held in view would leave no reason readable at all, so there the
 * reasons take the room alone.
 */
export function whyPlace(scroller: HTMLElement): WhyPlace {
  const why = scroller.querySelector<HTMLDetailsElement>(
    '[data-testid="file-trust-why"]',
  );
  const facts = scroller.querySelector<HTMLElement>(
    '[data-testid="file-trust-pinned"]',
  );
  if (why == null || !why.open) return "closed";
  if (facts == null) return "alone";
  const heading = why.querySelector<HTMLElement>("summary");
  const first = why.querySelector<HTMLElement>("li");
  const line =
    first == null
      ? 0
      : Number.parseFloat(getComputedStyle(first).lineHeight) ||
        first.offsetHeight;
  const needs = (heading?.offsetHeight ?? 0) + line;
  return scroller.clientHeight - facts.offsetHeight >= needs
    ? "under-facts"
    : "alone";
}

/**
 * Why Hylla asks, closed until the person wants it. Native `details`, so
 * keyboard and screen readers get it without extra wiring.
 */
export function WhyHyllaAsks({
  kind,
  onToggle,
}: {
  kind: FileViewerKind;
  /** Told when the reasons open or close, so their host can place them. */
  onToggle?: () => void;
}): ReactElement {
  return (
    <details data-testid="file-trust-why" className="group" onToggle={onToggle}>
      {/* inline-flex drops the native marker, so the chevron shows it opens.
          The outline sits inside the box: the part that scrolls clips one
          drawn outside it. */}
      <summary className="inline-flex min-h-11 cursor-pointer items-center gap-1 rounded-sm underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring">
        <HugeiconsIcon
          icon={ArrowRight01Icon}
          size={14}
          strokeWidth={2.25}
          aria-hidden="true"
          className="shrink-0 transition-transform group-open:rotate-90 motion-reduce:transition-none"
        />
        Why does Hylla ask?
      </summary>
      <ul className="flex list-disc flex-col gap-1 pl-5">
        <li>A file can carry code that attacks the program that opens it.</li>
        <li>{OPENS_WITH[kind]}</li>
        {kind === "pdf" && (
          <li>Hylla does not run scripts that are inside a PDF.</li>
        )}
        <li>A bug in the viewer could still let a bad file do harm.</li>
        <li>Hylla does not put the viewer in a sandbox yet.</li>
        <li>So Hylla does not open a file until you say you trust it.</li>
      </ul>
      <p className="mt-2">
        Know how to make this safe for any file? Help build it at{" "}
        {/* Kept whole where it fits; broken only where a narrow, zoomed
            phone leaves it no line to fit on. */}
        <span
          data-testid="file-trust-contribute"
          className="[overflow-wrap:anywhere]"
        >
          {REPO_ADDRESS}
        </span>
        .
      </p>
    </details>
  );
}

export interface FileTrustPromptProps {
  trust: AttachmentTrust;
  kind: FileViewerKind;
  /** The file's size in words a person reads at a glance. */
  sizeLabel: string;
  /** An answer is being saved: both buttons wait. */
  busy: boolean;
  /** Why the last answer could not be saved. */
  problem: string | null;
  onTrust: () => void;
  onDeny: () => void;
}

/** The question, the facts, the reasons and the two answers. */
export function FileTrustPrompt({
  trust,
  kind,
  sizeLabel,
  busy,
  problem,
  onTrust,
  onDeny,
}: FileTrustPromptProps): ReactElement {
  // The safe answer holds focus, so Enter on a prompt that just appeared
  // never opens the file; and it shows that it does, however the prompt was
  // opened.
  const deny = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (deny.current !== null) focusWithRing(deny.current);
  }, []);

  const scroller = useRef<HTMLElement>(null);
  const [why, setWhy] = useState<WhyPlace>("closed");
  const place = useCallback(() => {
    if (scroller.current !== null) setWhy(whyPlace(scroller.current));
  }, []);
  // A turn of the phone, or the keyboard, changes the room: placed again.
  useEffect(() => {
    const el = scroller.current;
    if (el === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(place);
    observer.observe(el);
    return () => observer.disconnect();
  }, [place]);
  // The reasons open below the fold of the part that scrolls; left there,
  // opening them looks like nothing happened. They are brought up: to just
  // under the held facts, or to the top where the facts are not held.
  useLayoutEffect(() => {
    const el = scroller.current;
    const opened = el?.querySelector<HTMLElement>(
      '[data-testid="file-trust-why"]',
    );
    if (el == null || opened == null || why === "closed") return;
    if (why === "alone") {
      opened.scrollIntoView?.({ block: "start" });
      return;
    }
    const facts = el.querySelector('[data-testid="file-trust-pinned"]');
    if (facts === null) return;
    const by =
      opened.getBoundingClientRect().top - facts.getBoundingClientRect().bottom;
    if (by > 0) el.scrollTop += by;
  }, [why]);

  return (
    <>
      <DialogHeader className="shrink-0 pr-10">
        <DialogTitle>Trust this file?</DialogTitle>
        <DialogDescription>
          {`${askedBecause(trust.state)} Open it only if you trust where it came from.`}
        </DialogDescription>
      </DialogHeader>
      <section
        ref={scroller}
        data-testid="file-trust-prompt"
        data-trust-state={trust.state}
        aria-label="About this file"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll
        tabIndex={0}
        className="flex min-h-0 flex-1 flex-col gap-3 overflow-auto rounded-md focus-visible:outline-2 focus-visible:outline-ring"
      >
        <FileTrustFacts
          trust={trust}
          kind={kind}
          sizeLabel={sizeLabel}
          pinned={why === "under-facts"}
        />
        <p>
          Trusting it lets Hylla open it now and next time. Hylla cannot make a
          bad file safe.
        </p>
        <WhyHyllaAsks kind={kind} onToggle={place} />
        <p
          data-testid="file-trust-remembered"
          className="text-xs text-muted-foreground"
        >
          {/* The phone's Settings has no trust list: decisions are listed
              and removed on the computer. */}
          {`Hylla remembers your answer for this file. If the file changes, it asks again. ${
            isPhoneBuild()
              ? "Change your answer in Hylla's Settings on your computer."
              : "Change your answer in Settings > Trusted folders."
          }`}
        </p>
        {problem !== null && (
          <Alert
            variant="destructive"
            data-tone="error"
            data-testid="file-trust-error"
          >
            <AlertTitle>Couldn&apos;t save your answer</AlertTitle>
            <AlertDescription>{problem}</AlertDescription>
          </Alert>
        )}
      </section>
      {/* The safe answer is the filled one, and stacked on a phone it is the
          lower one, nearest the thumb. Opening the file is the outlined one
          above it: reached on purpose, never by the eye's first landing. */}
      <DialogFooter className="shrink-0">
        <Button
          ref={deny}
          size="touch"
          className="aria-disabled:opacity-50"
          onClick={onDeny}
          aria-disabled={busy}
          data-testid="file-trust-deny"
        >
          Don&apos;t open
        </Button>
        <Button
          variant="outline"
          size="touch"
          className="aria-disabled:opacity-50"
          onClick={onTrust}
          aria-disabled={busy}
          data-testid="file-trust-allow"
        >
          Trust and open
        </Button>
      </DialogFooter>
    </>
  );
}

/** A file the person chose not to open: said calmly, with the way back. */
export function FileNotOpened({
  trust,
  onReconsider,
}: {
  trust: AttachmentTrust;
  onReconsider: () => void;
}): ReactElement {
  return (
    <div
      data-testid="file-trust-denied"
      role="status"
      className="flex flex-col items-start gap-3 rounded-md bg-muted p-3"
    >
      <p className="font-medium">You chose not to open this file.</p>
      <p>
        {`Hylla will not open ${trust.file_name} until you say you trust it.`}
      </p>
      <Button variant="outline" size="touch" onClick={onReconsider}>
        Decide again
      </Button>
    </div>
  );
}
