import type { ReactNode } from "react";
import { useState } from "react";

export function CardChildren({
  id,
  title,
  children,
  header,
  attention,
}: {
  id: string;
  title: string;
  children: ReactNode;
  header: ReactNode;
  attention: ReactNode;
}) {
  const key = `hylla:card-children:${encodeURIComponent(id)}`;
  const [expanded, setExpanded] = useState(() => {
    try {
      return localStorage.getItem(key) !== "false";
    } catch {
      return true;
    }
  });
  const [failure, setFailure] = useState<string | null>(null);
  return (
    <div data-board-tile={id} className="flex min-w-0 flex-col gap-1">
      {header}
      <button
        type="button"
        aria-label={`${expanded ? "Collapse" : "Expand"} sub-cards of ${title}`}
        aria-expanded={expanded}
        className="min-h-(--touch-target) rounded-md text-left text-small text-muted-foreground focus-visible:outline-2 focus-visible:outline-ring"
        onClick={() => {
          const next = !expanded;
          setExpanded(next);
          try {
            localStorage.setItem(key, String(next));
          } catch {
            setFailure(
              "This device cannot remember which sub-cards are expanded.",
            );
          }
        }}
      >
        {expanded ? "▾" : "▸"} Sub-cards
      </button>
      {expanded ? children : attention}
      {failure && (
        <p role="alert" data-tone="error">
          {failure}
        </p>
      )}
    </div>
  );
}
