/**
 * The OPTIONS panel: a few switches, each one thing Hylla's graph views may
 * need. Every switch is logged in the md under "## Prototype use", and each
 * row has "Into Hylla" for one the developer wants built.
 */

import { cn } from "@/lib/utils";
import { IntoHylla } from "./IntoHylla";
import { CHAIN_KIND_NAME, CHAIN_KINDS, type ChainKind, type ViewOptions } from "./options";

/** An option switched, as server.py's /api/use takes it. */
export interface OptionChange {
  readonly option: string;
  readonly value: string;
  readonly from: string;
  readonly item?: string;
}

export interface OptionsPanelProps {
  opts: ViewOptions;
  sections: readonly { id: string; title: string }[];
  /** Folded-in counts and loops left out, for collapsed sections. */
  folded: ReadonlyMap<string, number>;
  loopsDropped: number;
  busy: boolean;
  /** The last use-log line written, for the status line. */
  logged: string | null;
  onChange: (next: ViewOptions, change: OptionChange) => void;
  onBuild: (option: string, value: string | undefined, note: string) => Promise<boolean>;
  /**
   * Each row's unsent "Into Hylla" note, by option key, kept by the page: this
   * panel unmounts when a phone's Options closes or the side list folds away.
   */
  notes: ReadonlyMap<string, string>;
  onNote: (option: string, change: string | null | ((now: string | null) => string | null)) => void;
}

function Segmented<T extends string>({
  name,
  value,
  choices,
  onPick,
}: {
  name: string;
  value: T;
  choices: readonly (readonly [T, string])[];
  onPick: (v: T) => void;
}): React.ReactElement {
  return (
    <div className="flex flex-wrap gap-1">
      {choices.map(([v, label]) => (
        <label
          key={v}
          className={cn(
            "cursor-pointer rounded-3xl border px-2.5 py-1 text-sm has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-chain",
            value === v ? "border-primary bg-primary text-primary-foreground" : "border-muted-foreground/40 hover:bg-muted",
          )}
        >
          <input
            type="radio"
            name={name}
            value={v}
            checked={value === v}
            onChange={() => onPick(v)}
            className="sr-only"
          />
          {label}
        </label>
      ))}
    </div>
  );
}

function Row({
  title,
  children,
  build,
}: {
  title: string;
  children: React.ReactNode;
  build: React.ReactNode;
}): React.ReactElement {
  return (
    <fieldset className="flex flex-col gap-1.5 border-t pt-2">
      {/* The legend names the group for a screen reader; the line below shows it beside its button. */}
      <legend className="sr-only">{title}</legend>
      <div className="flex items-center justify-between gap-2">
        <span aria-hidden="true" className="text-xs font-semibold">
          {title}
        </span>
        {build}
      </div>
      {children}
    </fieldset>
  );
}

export function OptionsPanel({
  opts,
  sections,
  folded,
  loopsDropped,
  busy,
  logged,
  onChange,
  onBuild,
  notes,
  onNote,
}: OptionsPanelProps): React.ReactElement {
  const build = (option: string, label: string, value?: string) => (
    <IntoHylla
      compact
      about={label}
      busy={busy}
      onWrite={(note) => onBuild(option, value, note)}
      note={notes.get(option) ?? null}
      onNote={(change) => onNote(option, change)}
    />
  );
  const onOff = (b: boolean) => (b ? "on" : "off");

  return (
    <section aria-labelledby="options-heading" className="flex flex-col gap-3 rounded-2xl border p-3" data-testid="options-panel">
      <div>
        <h2 id="options-heading" className="font-semibold">
          Options
        </h2>
        <p className="text-xs text-muted-foreground">Each switch is logged under “Prototype use” in the md.</p>
      </div>

      <Row title="Layout" build={build("layout", "Layout", opts.layout)}>
        <Segmented
          name="opt-layout"
          value={opts.layout}
          choices={[
            ["flow", "Flow"],
            ["graph", "Knowledge graph"],
          ]}
          onPick={(v) => onChange({ ...opts, layout: v }, { option: "layout", value: v, from: opts.layout })}
        />
      </Row>

      <Row title="Flow direction" build={build("direction", "Flow direction", opts.direction)}>
        <Segmented
          name="opt-direction"
          value={opts.direction}
          choices={[
            ["lr", "Left to right"],
            ["tb", "Top to bottom"],
          ]}
          onPick={(v) => onChange({ ...opts, direction: v }, { option: "direction", value: v, from: opts.direction })}
        />
        <p className="text-xs text-muted-foreground">The start of the flow is up. The arrow keys follow it.</p>
      </Row>

      <Row title="Highlight depth" build={build("depth", "Highlight depth", opts.depth)}>
        <Segmented
          name="opt-depth"
          value={opts.depth}
          choices={[
            ["1", "1 step"],
            ["2", "2 steps"],
            ["all", "Whole chain"],
          ]}
          onPick={(v) => onChange({ ...opts, depth: v }, { option: "depth", value: v, from: opts.depth })}
        />
      </Row>

      <Row title="The chain counts" build={build("chain", "Which edge kinds the chain counts")}>
        <div className="flex flex-wrap gap-x-3 gap-y-1">
          {CHAIN_KINDS.map((k: ChainKind) => {
            const on = opts.chainKinds.includes(k);
            return (
              <label key={k} className="flex min-h-6 cursor-pointer items-center gap-1.5 text-sm">
                <input
                  type="checkbox"
                  checked={on}
                  className="size-4 accent-[var(--chain)]"
                  onChange={() =>
                    onChange(
                      {
                        ...opts,
                        chainKinds: on ? opts.chainKinds.filter((x) => x !== k) : [...opts.chainKinds, k],
                      },
                      { option: `chain-${k}`, value: onOff(!on), from: onOff(on) },
                    )
                  }
                />
                {CHAIN_KIND_NAME[k]}
              </label>
            );
          })}
        </div>
        <p className="text-xs text-muted-foreground">
          Contains off: the chain stays among decisions. Contains on: it also walks through sections and context
          items (the whole picture, the 4/4), which lights most of the plan.
        </p>
      </Row>

      <Row title="Sections" build={build("group", "Group by section", onOff(opts.group))}>
        <label className="flex min-h-6 cursor-pointer items-center gap-1.5 text-sm">
          <input
            type="checkbox"
            checked={opts.group}
            className="size-4 accent-[var(--chain)]"
            onChange={() =>
              onChange({ ...opts, group: !opts.group }, { option: "group", value: onOff(!opts.group), from: onOff(opts.group) })
            }
          />
          Group by section
        </label>
        <details className="text-sm">
          <summary className="cursor-pointer rounded focus-visible:outline-2 focus-visible:outline-ring">
            Collapse a section to one node ({opts.collapsed.length} collapsed)
          </summary>
          <div className="mt-1 flex flex-col gap-0.5">
            {sections.map((s) => {
              const on = opts.collapsed.includes(s.id);
              return (
                <label key={s.id} className="flex min-h-6 cursor-pointer items-center gap-1.5">
                  <input
                    type="checkbox"
                    checked={on}
                    className="size-4 accent-[var(--chain)]"
                    onChange={() =>
                      onChange(
                        {
                          ...opts,
                          collapsed: on ? opts.collapsed.filter((x) => x !== s.id) : [...opts.collapsed, s.id],
                        },
                        { option: "collapse", value: onOff(!on), from: onOff(on), item: s.id },
                      )
                    }
                  />
                  {s.title}
                  {on && folded.has(s.id) && <span className="text-muted-foreground">({folded.get(s.id)} in)</span>}
                </label>
              );
            })}
            {loopsDropped > 0 && (
              <p className="text-xs text-muted-foreground">
                {loopsDropped} moved {loopsDropped === 1 ? "edge" : "edges"} left out: each would have run both up and down.
              </p>
            )}
            <div className="mt-1 flex">{build("collapse", "Collapse a section to one node")}</div>
          </div>
        </details>
      </Row>

      <Row title="Names shown" build={build("labels", "Label density", opts.labels)}>
        <Segmented
          name="opt-labels"
          value={opts.labels}
          choices={[
            ["all", "All"],
            ["chain", "Focus and chain only"],
          ]}
          onPick={(v) => onChange({ ...opts, labels: v }, { option: "labels", value: v, from: opts.labels })}
        />
      </Row>

      <Row title="Show decisions" build={build("show", "Show answered or unanswered", opts.show)}>
        <Segmented
          name="opt-show"
          value={opts.show}
          choices={[
            ["all", "All"],
            ["unanswered", "Unanswered"],
            ["answered", "Answered"],
          ]}
          onPick={(v) => onChange({ ...opts, show: v }, { option: "show", value: v, from: opts.show })}
        />
      </Row>

      <p className="text-xs text-muted-foreground" role="status" data-testid="use-logged">
        {logged ?? "Nothing logged yet this visit."}
      </p>
    </section>
  );
}
