import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import type { SettingsTab } from "@/modules/settings/openSettingsWindow";
import {
  type RefObject,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  type SettingEntry,
  searchSettings,
  TAB_LABELS,
} from "../settingsIndex";

/**
 * The mark a found row carries; one rule in globals.css draws it. Its own
 * name: the file search's rows carry `data-search-hit` as their identity, and
 * under a shared name the ring would mark every one of them.
 */
const HIT = "data-setting-found";

/** How long a row may take to appear after its tab opens, before saying so. */
const FIND_WITHIN_MS = 2_000;

const FOCUSABLE =
  'input, select, textarea, button, [role="switch"], [role="combobox"], [tabindex]:not([tabindex="-1"])';

function findRow(panel: Element | null, title: string): HTMLElement | null {
  if (!panel) return null;
  for (const el of panel.querySelectorAll<HTMLElement>(
    "[data-setting-title]",
  )) {
    if (el.dataset.settingTitle === title) return el;
  }
  return null;
}

/** Takes the mark off every row, as a tab change or a new search does. */
export function clearSearchHit(): void {
  for (const el of document.querySelectorAll(`[${HIT}]`)) {
    el.removeAttribute(HIT);
  }
}

function markRow(el: HTMLElement): void {
  clearSearchHit();
  el.setAttribute(HIT, "");
  const reduce =
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  el.scrollIntoView?.({
    block: "center",
    behavior: reduce ? "auto" : "smooth",
  });
  // The row's own control, so a keyboard user can change it at once.
  const control = el.querySelector<HTMLElement>(FOCUSABLE);
  if (control) {
    control.focus({ preventScroll: true });
  } else {
    el.tabIndex = -1;
    el.focus({ preventScroll: true });
  }
}

/**
 * Opens a found setting: its tab first, then — once the tab has drawn it —
 * the row, marked and focused. A row hidden behind a switch is reached
 * through that switch, and the person is told why.
 */
export function useSettingJump(
  panelRef: RefObject<HTMLElement | null>,
  setTab: (tab: SettingsTab) => void,
): { jump: (entry: SettingEntry) => void; said: string } {
  const [target, setTarget] = useState<{ entry: SettingEntry } | null>(null);
  const [said, setSaid] = useState("");

  useEffect(() => {
    if (!target) return;
    const { entry } = target;
    const started = performance.now();
    let timer: ReturnType<typeof setTimeout> | null = null;
    const look = () => {
      const panel = panelRef.current;
      const own = findRow(panel, entry.title);
      const via = own ?? (entry.under ? findRow(panel, entry.under) : null);
      if (via) {
        markRow(via);
        const tab = TAB_LABELS[entry.tab];
        setSaid(
          own
            ? `${entry.title}, in ${tab}.`
            : `${entry.title} shows when ${entry.under} is on.`,
        );
        return;
      }
      if (performance.now() - started < FIND_WITHIN_MS) {
        timer = setTimeout(look, 50);
        return;
      }
      setSaid(`${entry.title} is not on this page right now.`);
    };
    look();
    return () => {
      if (timer !== null) clearTimeout(timer);
    };
  }, [target, panelRef]);

  return {
    jump: (entry) => {
      setTab(entry.tab);
      setTarget({ entry });
    },
    said,
  };
}

/**
 * Finds any setting by its title, its description or other words for it,
 * across every tab this build shows.
 */
export function SettingsSearch({
  tabs,
  phone,
  said,
  onPick,
}: {
  tabs: readonly SettingsTab[];
  phone: boolean;
  /** What the last pick did, read out and shown. */
  said: string;
  onPick: (entry: SettingEntry) => void;
}) {
  const [query, setQuery] = useState("");
  const results = useMemo(
    () => searchSettings(query, tabs, phone),
    [query, tabs, phone],
  );
  const listId = useId();
  const listRef = useRef<HTMLUListElement>(null);
  const searching = query.trim() !== "";

  const pick = (entry: SettingEntry) => {
    setQuery("");
    onPick(entry);
  };

  const status = !searching
    ? said
    : results.length === 0
      ? `No setting matches “${query.trim()}”.`
      : results.length === 1
        ? "1 setting matches."
        : `${results.length} settings match.`;

  return (
    <search className="mb-4 flex flex-col gap-1.5">
      <Input
        type="search"
        aria-label="Search settings"
        placeholder="Search settings"
        aria-controls={searching ? listId : undefined}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && results[0]) {
            e.preventDefault();
            pick(results[0]);
          } else if (e.key === "Escape" && query !== "") {
            e.preventDefault();
            e.stopPropagation();
            setQuery("");
          } else if (e.key === "ArrowDown" && results[0]) {
            e.preventDefault();
            listRef.current?.querySelector("button")?.focus();
          }
        }}
        autoComplete="off"
        autoCapitalize="off"
        spellCheck={false}
        className={cn(phone ? "h-11" : "h-9 md:text-[0.8125rem]")}
      />
      {searching && results.length > 0 ? (
        <ul
          id={listId}
          ref={listRef}
          aria-label="Matching settings"
          className="flex flex-col gap-0.5 rounded-lg border border-border/60 bg-card/60 p-1"
        >
          {results.map((entry) => (
            <li key={`${entry.tab}:${entry.title}`}>
              <button
                type="button"
                onClick={() => pick(entry)}
                onKeyDown={(e) => {
                  const items = [
                    ...(listRef.current?.querySelectorAll("button") ?? []),
                  ];
                  const at = items.indexOf(e.currentTarget);
                  if (e.key === "ArrowDown") {
                    e.preventDefault();
                    items[at + 1]?.focus();
                  } else if (e.key === "ArrowUp") {
                    e.preventDefault();
                    (items[at - 1] ?? null)?.focus();
                  }
                }}
                className={cn(
                  "flex w-full flex-col items-start gap-0.5 rounded-md px-2.5 text-left hover:bg-accent focus-visible:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  phone ? "min-h-11 py-2" : "min-h-8 py-1.5",
                )}
              >
                <span className="text-[0.78125rem] font-medium">
                  {entry.title}
                </span>
                <span className="text-[0.6875rem] text-muted-foreground">
                  {TAB_LABELS[entry.tab]}
                  {entry.under ? ` · shows when ${entry.under} is on` : ""}
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      <p
        role="status"
        aria-label="Search result"
        className="min-h-[1lh] text-[0.6875rem] text-muted-foreground"
      >
        {status}
      </p>
    </search>
  );
}
