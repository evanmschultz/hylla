import type { KanbanFreeCard } from "@/lib/hylla";
import { useLayoutEffect, useRef } from "react";

export function CardBreadcrumb({
  card,
  cards,
  onOpen,
}: {
  card: KanbanFreeCard;
  cards: readonly KanbanFreeCard[];
  onOpen: (id: string) => void;
}) {
  const current = useRef<HTMLSpanElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a newly opened card must scroll its crumb into view, though the ref object stays the same.
  useLayoutEffect(() => {
    current.current?.scrollIntoView?.({ block: "nearest", inline: "end" });
  }, [card.id]);
  const parents: KanbanFreeCard[] = [];
  const seen = new Set([card.id]);
  let id = card.parent;
  while (id !== undefined && !seen.has(id)) {
    seen.add(id);
    const parent = cards.find((c) => c.id === id);
    if (!parent) break;
    parents.unshift(parent);
    id = parent.parent;
  }
  if (parents.length === 0) return null;
  return (
    <nav
      aria-label="Card breadcrumb"
      className="flex min-w-0 items-center gap-1 overflow-x-auto whitespace-nowrap px-1 text-small"
    >
      {parents.map((parent) => (
        <span key={parent.id} className="contents">
          <button
            type="button"
            className="min-h-(--touch-target) shrink-0 rounded-sm text-left text-muted-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
            onClick={() => onOpen(parent.id)}
          >
            {parent.title}
          </button>
          <span aria-hidden>›</span>
        </span>
      ))}
      <span ref={current} aria-current="page" className="shrink-0">
        {card.title}
      </span>
    </nav>
  );
}
