/**
 * Find in the open card file (DL-677 item 5): words typed here are found in
 * the file as it shows, each hit marked, the current one brought into view
 * and counted "N of M", with next and previous.
 *
 * Meaning search (DL-677 item 6) is offered only where Hylla can tell the
 * file has embeddings. Nothing reports that for a single file yet, so the
 * bar says so in one line instead of offering a search that could not work.
 */

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import ArrowDown01Icon from "@hugeicons/core-free-icons/ArrowDown01Icon";
import ArrowUp01Icon from "@hugeicons/core-free-icons/ArrowUp01Icon";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type KeyboardEvent,
  type ReactElement,
  useEffect,
  useRef,
  useState,
} from "react";
import type { FileFinder, FindState } from "./lib/cardFileView";

/** How long typing must rest before the file is searched. */
const SEARCH_AFTER_MS = 150;

/** Said where meaning search would be, while no file can report embeddings. */
export const MEANING_SEARCH_ABSENT =
  "Meaning search is not offered: Hylla cannot yet tell if this file has embeddings.";

/** What the count says, for a query and where its search stands. */
export function findLabel(query: string, state: FindState | null): string {
  if (query === "") return "";
  if (state === null) return "Searching…";
  if (state.count === 0) return "No matches";
  return `${state.at} of ${state.count}`;
}

export function FindBar({
  finder,
  onClose,
}: {
  finder: FileFinder;
  onClose: () => void;
}): ReactElement {
  const [query, setQuery] = useState("");
  const [state, setState] = useState<FindState | null>(null);
  const input = useRef<HTMLInputElement>(null);
  // The newest search wins: an older one that answers late says nothing.
  const asked = useRef(0);

  useEffect(() => {
    input.current?.focus();
  }, []);

  useEffect(() => {
    const mine = ++asked.current;
    setState(null);
    const timer = setTimeout(() => {
      void finder.find(query).then((got) => {
        if (mine === asked.current) setState(got);
      });
    }, SEARCH_AFTER_MS);
    return () => clearTimeout(timer);
  }, [query, finder]);

  // Closing the bar takes the marks off the file.
  useEffect(() => () => finder.clear(), [finder]);

  const step = (by: 1 | -1) => {
    if (query === "" || state === null || state.count === 0) return;
    const mine = ++asked.current;
    void (by === 1 ? finder.next() : finder.previous()).then((got) => {
      if (mine === asked.current) setState(got);
    });
  };
  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      step(e.shiftKey ? -1 : 1);
    } else if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    }
  };

  const none = query === "" || state === null || state.count === 0;
  const label = findLabel(query, state);
  const control = "aria-disabled:opacity-50";
  return (
    <div data-testid="find-bar" className="flex flex-col gap-1 px-2 pb-2">
      <search aria-label="Find" className="flex items-center gap-1">
        <Input
          ref={input}
          type="search"
          inputMode="search"
          enterKeyHint="search"
          aria-label="Find in this file"
          placeholder="Find in this file"
          value={query}
          onChange={(e) => setQuery(e.currentTarget.value)}
          onKeyDown={onKeyDown}
          className="h-(--touch-target) min-w-0 flex-1"
        />
        <p
          data-testid="find-count"
          aria-live="polite"
          aria-atomic="true"
          className="min-w-16 text-center text-label tabular-nums"
        >
          {label}
        </p>
        {/* aria-disabled, not disabled, with nothing to step through: a
            disabled control drops keyboard focus to the page. */}
        <Button
          type="button"
          variant="outline"
          size="icon-touch"
          aria-label="Previous match"
          aria-disabled={none || undefined}
          className={control}
          onClick={() => step(-1)}
        >
          <HugeiconsIcon icon={ArrowUp01Icon} strokeWidth={2} />
        </Button>
        <Button
          type="button"
          variant="outline"
          size="icon-touch"
          aria-label="Next match"
          aria-disabled={none || undefined}
          className={control}
          onClick={() => step(1)}
        >
          <HugeiconsIcon icon={ArrowDown01Icon} strokeWidth={2} />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-touch"
          aria-label="Close find"
          onClick={onClose}
        >
          <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
        </Button>
      </search>
      <p
        data-testid="find-meaning"
        className="px-1 text-small text-muted-foreground"
      >
        {MEANING_SEARCH_ABSENT}
      </p>
    </div>
  );
}
