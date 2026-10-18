/**
 * "Trust this folder?" — asked before Hylla opens a linked file that sits
 * outside every folder the person trusts (the VS Code model, DL-428, DL-459).
 * A file inside a trusted folder never reaches this prompt (DL-677 item 3).
 *
 * A file can carry content that attacks the program that opens it, and Hylla
 * does not sandbox its viewers, so the person decides first. The desktop
 * holds the file's bytes back until they say yes; this is only how the
 * question is put, on the desktop and the phone alike.
 *
 * It renders the parts of a dialog, not a dialog: the card's file open hosts
 * it, and "Trust folder and open" opens the file where every file opens.
 *
 * Two answers: "Trust folder and open" trusts the folder the file lives in,
 * so every file there opens after it; "Don't open" is remembered for this
 * one file. Escape and the close button are neither: they leave the file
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
import { Fold } from "@/components/ui/fold-bar";
import type { AttachmentTrust } from "@/lib/hylla";
import { REPO_ADDRESS } from "@/lib/repository";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  type ReactElement,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

/** What kind of file it is, which decides what the facts call it. */
export type FileViewerKind = "pdf" | "image" | "text" | "file";

const TYPE_WORD: Record<FileViewerKind, string> = {
  pdf: "PDF",
  image: "Image",
  text: "Text",
  file: "File",
};

/** Said for every kind: a linked file opens where every file opens (DL-456). */
const OPENS_WITH =
  "Hylla opens it in its own file viewer, where every file opens.";

/** Said under the title: why the question is being asked now. */
export function askedBecause(state: AttachmentTrust["state"]): string {
  switch (state) {
    case "changed":
      return "This file changed since you last decided. So Hylla asks again.";
    case "denied":
      return "You chose not to open this file. You can change that here.";
    default:
      return "This file is outside every folder you trust.";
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
      <dt className="text-small text-muted-foreground">{label}</dt>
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
            className="block rounded-md bg-muted px-2 py-1 font-mono text-body break-all"
          >
            {trust.path}
          </code>
        </Fact>
      </dl>
      <dl className="-mt-2 flex flex-col gap-2">
        {trust.folder !== undefined && (
          // What a yes covers: the whole folder, not this one file. First
          // under the held facts, so it is read with them; not held itself,
          // which on a small screen would leave no room to read the reasons.
          <Fact label="Folder you would trust">
            <code
              data-testid="file-trust-folder"
              className="block rounded-md bg-muted px-2 py-1 font-mono text-body break-all"
            >
              {trust.folder}
            </code>
          </Fact>
        )}
        {trust.commit !== undefined && (
          // The bytes asked about are this commit's, not today's file.
          <Fact label="Commit">
            <code
              data-testid="file-trust-commit"
              className="font-mono break-all"
            >
              {trust.commit}
            </code>
          </Fact>
        )}
        <Fact label="Size and type">
          {`${sizeLabel} · ${TYPE_WORD[kind]} (${trust.media_type})`}
        </Fact>
        <Fact label="Attached by">{trust.attached_by}</Fact>
        <Fact label="Attached to">{attachedTo(trust)}</Fact>
        <Fact label="In a trusted folder">
          <span data-testid="file-trust-inside">
            {trust.trusted_folder === undefined
              ? "No"
              : `Yes: ${trust.trusted_folder}`}
          </span>
        </Fact>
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
  const why = scroller.querySelector<HTMLElement>(
    '[data-testid="file-trust-why"]',
  );
  const facts = scroller.querySelector<HTMLElement>(
    '[data-testid="file-trust-pinned"]',
  );
  const open =
    why?.querySelector("[data-fold-press]")?.getAttribute("aria-expanded") ===
    "true";
  if (why == null || !open) return "closed";
  if (facts == null) return "alone";
  const heading = why.querySelector<HTMLElement>("[data-fold-bar]");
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

/** Why Hylla asks, closed until the person wants it. */
export function WhyHyllaAsks({
  onToggle,
}: {
  /**
   * Told when the reasons have opened or closed, once they show as they
   * now are, so their host can place them.
   */
  onToggle?: () => void;
}): ReactElement {
  const [folded, setFolded] = useState(true);
  const shown = useRef(folded);
  useLayoutEffect(() => {
    if (shown.current === folded) return;
    shown.current = folded;
    onToggle?.();
  }, [folded, onToggle]);
  return (
    <Fold
      title="Why does Hylla ask?"
      testId="file-trust-why"
      folded={folded}
      onFoldedChange={setFolded}
    >
      <ul className="flex list-disc flex-col gap-1 pl-5">
        <li>A file can carry code that attacks the program that opens it.</li>
        <li>{OPENS_WITH}</li>
        <li>A bug in the viewer could still let a bad file do harm.</li>
        <li>Hylla does not put the viewer in a sandbox yet.</li>
        <li>
          So Hylla opens a file only from a folder you trust, as VS Code does.
        </li>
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
    </Fold>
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
        <DialogTitle>
          {trust.folder === undefined
            ? "Trust this file?"
            : "Trust this folder?"}
        </DialogTitle>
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
          Trusting the folder opens this file and every file in it, now and
          later, with no more questions. Hylla cannot make a bad file safe.
        </p>
        <WhyHyllaAsks onToggle={place} />
        <p
          data-testid="file-trust-remembered"
          className="text-small text-muted-foreground"
        >
          {/* The phone's Settings has no trust list: decisions are listed
              and removed on the computer. */}
          {`"Don't open" is kept for this file only. ${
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
          {trust.folder === undefined
            ? "Trust and open"
            : "Trust folder and open"}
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
      <p>You chose not to open this file.</p>
      <p>
        {`Hylla will not open ${trust.file_name} until you say you trust it.`}
      </p>
      <Button variant="outline" size="touch" onClick={onReconsider}>
        Decide again
      </Button>
    </div>
  );
}
