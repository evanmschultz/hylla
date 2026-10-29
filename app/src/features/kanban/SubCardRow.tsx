import {
  fieldDraftKey,
  readFieldDraft,
  readFieldDraftsUnder,
} from "@/lib/fieldDraft";
import type { KanbanColumn, KanbanFreeCard, KanbanTag } from "@/lib/hylla";
import { type ReactNode, useState } from "react";
import { CardHeader, colourStyle } from "./CardHeader";

export function SubCardRow({
  card,
  columns,
  kinds,
  title,
  children,
  onOpen,
  onMove,
  openLabel,
  attention,
}: {
  attention?: ReactNode;
  openLabel?: string;
  card: KanbanFreeCard;
  columns: readonly KanbanColumn[];
  kinds?: readonly KanbanTag[];
  title: ReactNode;
  children?: ReactNode;
  onOpen: (button: HTMLButtonElement) => void;
  onMove?: (column: string) => Promise<boolean>;
}) {
  const key = `hylla:sub-card-expanded:${encodeURIComponent(card.id)}`;
  const [expanded, setExpanded] = useState(() => {
    try {
      return localStorage.getItem(key) === "true";
    } catch {
      return false;
    }
  });
  const [failure, setFailure] = useState<string | null>(null);
  const answers = readFieldDraftsUnder(fieldDraftKey("board-answer", card.id));
  const draft =
    readFieldDraft(fieldDraftKey("board-comment", card.id)).trim() !== "" ||
    answers?.some((d) => d.text.trim() !== "");
  const open = card.questions.filter((q) => q.answers.length === 0).length;
  return (
    <div
      data-sub-card-row={card.id}
      className="min-w-0 rounded-md border border-l-4 bg-background p-1"
      style={colourStyle(columns.find((c) => c.name === card.column)?.colour)}
    >
      <CardHeader
        card={card}
        columns={columns}
        kinds={kinds}
        onMove={onMove}
        compact={!expanded}
        attention={
          (open > 0 || draft || answers === null) && (
            <span
              data-sub-card-attention=""
              className={
                expanded
                  ? "text-small"
                  : "max-w-16 shrink-0 truncate text-small"
              }
              aria-label={`${open > 0 ? `${open} open question${open === 1 ? "" : "s"}` : ""}${draft ? " · Unsent draft" : ""}${answers === null ? " · Draft status unavailable" : ""}`}
              title={`${open} open question${open === 1 ? "" : "s"}${draft ? " · Unsent draft" : ""}${answers === null ? " · Draft status unavailable" : ""}`}
            >
              {expanded ? (
                <>
                  {open > 0 && `${open} open question${open === 1 ? "" : "s"}`}
                  {open > 0 && draft && " · "}
                  {draft && "Unsent draft"}
                  {answers === null &&
                    `${open > 0 || draft ? " · " : ""}Draft status unavailable`}
                </>
              ) : (
                <>
                  <span className="sr-only">
                    {open > 0 &&
                      `${open} open question${open === 1 ? "" : "s"}`}
                    {open > 0 && draft && " · "}
                    {draft && "Unsent draft"}
                    {answers === null &&
                      `${open > 0 || draft ? " · " : ""}Draft status unavailable`}
                  </span>
                  <span aria-hidden>
                    {open > 0 && `${open} open`}
                    {draft && `${open > 0 ? " · " : ""}Draft`}
                    {answers === null && "Draft ?"}
                  </span>
                </>
              )}
            </span>
          )
        }
        title={
          <div className="flex min-w-0 items-center gap-1">
            <button
              type="button"
              aria-label={`${expanded ? "Collapse" : "Expand"} ${card.title}`}
              aria-expanded={expanded}
              className="min-h-(--touch-target) min-w-(--touch-target) rounded focus-visible:outline-2 focus-visible:outline-ring"
              onClick={() => {
                const next = !expanded;
                setExpanded(next);
                try {
                  localStorage.setItem(key, String(next));
                } catch {
                  setFailure(
                    "This device cannot remember the card's expanded state.",
                  );
                }
              }}
            >
              {expanded ? "▾" : "▸"}
            </button>
            <button
              type="button"
              data-sub-card-id={card.id}
              title={card.title}
              aria-label={openLabel ?? `Open ${card.title}`}
              className={`min-h-(--touch-target) min-w-0 flex-1 rounded text-left focus-visible:outline-2 focus-visible:outline-ring ${expanded ? "wrap-anywhere" : "truncate"}`}
              onClick={(e) => onOpen(e.currentTarget)}
            >
              {title}
            </button>
          </div>
        }
      >
        {expanded && (
          <>
            <span className="text-small text-muted-foreground">
              by {card.author}
            </span>
            {children}
          </>
        )}
        {attention}
        {failure && (
          <p role="alert" data-tone="error">
            {failure}
          </p>
        )}
      </CardHeader>
    </div>
  );
}
