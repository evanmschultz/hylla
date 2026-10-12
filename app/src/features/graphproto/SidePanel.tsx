/**
 * The panel a pinned node docks on the right: what it is, its options (board),
 * and its chain, nearest first.
 */

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { Cancel01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useState } from "react";
import type { Chain } from "./chain";
import { CHOICE_NOTE, type Choice } from "./choices";
import type { NodeFace } from "./ProtoCanvas";
import type { BoardData, CodeData } from "./protoData";

/** Rows shown per side before "Show all"; the rest are counted, never hidden unsaid. */
const FIRST_ROWS = 40;

interface Props {
  data: BoardData | CodeData;
  id: string;
  face: NodeFace;
  kind: string;
  chain: Chain;
  faceOf: (id: string) => NodeFace;
  preview: string | null;
  onPreview: (option: string | null) => void;
  previewCount: number;
  choices: readonly Choice[];
  onChoose: ((option: string) => void) | null;
  onGo: (id: string) => void;
  /** Esc anywhere in the panel: one step back, as on the graph. */
  onEscape: () => void;
  onClose: () => void;
}

export function SidePanel(props: Props) {
  const { data, id, face, kind, chain } = props;
  const board = "node" in data ? data.node.get(id) : undefined;
  const file = "file" in data ? data.file.get(id) : undefined;
  return (
    <aside
      aria-label={`Pinned: ${face.tag ? `${face.tag} ` : ""}${face.title}`}
      // Docked right when there is room; on a narrow screen it takes the
      // lower part of the stage at full width, and the graph keeps the larger
      // share, since its view starts readable and is panned (see ProtoCanvas).
      // Whatever it holds scrolls inside it and never spills onto the legend.
      className="flex max-h-[45%] w-full shrink-0 flex-col overflow-hidden border-t border-border bg-card text-card-foreground md:max-h-none md:w-[25rem] md:border-t-0 md:border-l"
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        e.preventDefault();
        props.onEscape();
      }}
    >
      <div className="flex items-start gap-2 border-b border-border p-4">
        <div className="min-w-0 flex-1">
          <div className="text-xs text-muted-foreground">{kind}</div>
          <h2 className="mt-1 text-lg leading-snug font-semibold break-words">
            {face.tag ? (
              <span className="mr-1.5 text-muted-foreground">{face.tag}</span>
            ) : null}
            {face.title}
          </h2>
        </div>
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label="Unpin (Esc)"
          onClick={props.onClose}
        >
          <HugeiconsIcon icon={Cancel01Icon} size={16} strokeWidth={2} />
        </Button>
      </div>
      <div className="min-h-0 flex-1 space-y-5 overflow-y-auto p-4">
        {file !== undefined ? (
          <p className="text-sm break-all text-muted-foreground">
            {file ||
              "No file: a name the code uses but graphify did not resolve."}
          </p>
        ) : null}
        {board?.question ? (
          <section>
            <h3 className="text-xs font-medium tracking-wide text-muted-foreground uppercase">
              Question
            </h3>
            <p className="mt-1 text-sm leading-relaxed">{board.question}</p>
          </section>
        ) : null}
        {board && board.options.length > 0 ? (
          <section>
            <h3 className="text-xs font-medium tracking-wide text-muted-foreground uppercase">
              Options — click one to see what it touches
            </h3>
            <ul className="mt-2 space-y-2">
              {board.options.map((o) => {
                const on = props.preview === o.label;
                const chosen = props.choices.filter(
                  (c) => c.option === o.label,
                );
                return (
                  <li key={o.label}>
                    <button
                      type="button"
                      aria-pressed={on}
                      onClick={() => props.onPreview(on ? null : o.label)}
                      className={cn(
                        "w-full rounded-xl border p-3 text-left text-sm leading-relaxed transition-colors",
                        on
                          ? "border-[var(--terminal-ansi-yellow,#ccbb44)] bg-[color-mix(in_oklab,var(--terminal-ansi-yellow,#ccbb44)_12%,transparent)]"
                          : "border-border hover:bg-muted",
                      )}
                    >
                      <span className="mr-1.5 font-semibold">{o.label}</span>
                      {o.rec ? (
                        <Badge
                          variant="secondary"
                          className="mr-1.5 align-middle"
                        >
                          Rec
                        </Badge>
                      ) : null}
                      {o.text || o.short}
                    </button>
                    {on ? (
                      <div className="mt-2 flex flex-wrap items-center gap-2 px-1">
                        <span className="text-sm">
                          Touches <b>{props.previewCount}</b>{" "}
                          {props.previewCount === 1 ? "decision" : "decisions"}
                        </span>
                        {props.onChoose !== null ? (
                          <Button
                            size="sm"
                            className="ml-auto"
                            onClick={() => props.onChoose?.(o.label)}
                          >
                            Choose {o.label}
                          </Button>
                        ) : null}
                      </div>
                    ) : null}
                    {chosen.length > 0 ? (
                      <p
                        className="mt-1 px-1 text-xs text-muted-foreground"
                        role="status"
                      >
                        Chosen{" "}
                        {new Date(
                          chosen[chosen.length - 1].at,
                        ).toLocaleString()}
                        . {CHOICE_NOTE}
                      </p>
                    ) : null}
                  </li>
                );
              })}
            </ul>
          </section>
        ) : null}
        {board && board.unblocks.length > 0 ? (
          <section>
            <h3 className="text-xs font-medium tracking-wide text-muted-foreground uppercase">
              Answering this unblocks
            </h3>
            <ul className="mt-1 list-disc space-y-1 pl-5 text-sm leading-relaxed">
              {board.unblocks.map((u) => (
                <li key={u}>{u}</li>
              ))}
            </ul>
          </section>
        ) : null}
        <ChainList
          title="Relies on (left)"
          rows={chain.up}
          faceOf={props.faceOf}
          onGo={props.onGo}
        />
        <ChainList
          title="Relied on by (right)"
          rows={chain.down}
          faceOf={props.faceOf}
          onGo={props.onGo}
        />
      </div>
    </aside>
  );
}

function ChainList({
  title,
  rows,
  faceOf,
  onGo,
}: {
  title: string;
  rows: ReadonlyMap<string, number>;
  faceOf: (id: string) => NodeFace;
  onGo: (id: string) => void;
}) {
  const [all, setAll] = useState(false);
  const sorted = [...rows].sort((a, b) => a[1] - b[1]);
  const shown = all ? sorted : sorted.slice(0, FIRST_ROWS);
  return (
    <section>
      <h3 className="text-xs font-medium tracking-wide text-muted-foreground uppercase">
        {title}: {rows.size.toLocaleString()}
      </h3>
      {rows.size === 0 ? (
        <p className="mt-1 text-sm text-muted-foreground">Nothing.</p>
      ) : (
        <ul className="mt-1">
          {shown.map(([id, step]) => {
            const f = faceOf(id);
            return (
              <li key={id}>
                <button
                  type="button"
                  onClick={() => onGo(id)}
                  className="flex w-full items-baseline gap-2 rounded-md px-1.5 py-1 text-left text-sm hover:bg-muted"
                >
                  <span
                    className="w-5 shrink-0 text-right text-xs tabular-nums text-muted-foreground"
                    title={`${step} steps away`}
                  >
                    {step}
                  </span>
                  <span className="min-w-0 truncate">
                    {f.tag ? (
                      <span className="mr-1 font-medium">{f.tag}</span>
                    ) : null}
                    {f.title}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
      {sorted.length > shown.length ? (
        <Button
          variant="link"
          size="sm"
          className="px-1.5"
          onClick={() => setAll(true)}
        >
          Show all {sorted.length.toLocaleString()} (
          {(sorted.length - shown.length).toLocaleString()} more)
        </Button>
      ) : null}
    </section>
  );
}
