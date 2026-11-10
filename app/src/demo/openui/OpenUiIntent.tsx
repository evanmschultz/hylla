import { PaintBoardIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";

/**
 * DEMO ONLY. Spec point 6 states an intent no page can show yet: Hylla's
 * screens described in OpenUI, changed through MCP tools, with today's look
 * as the default. Drawn as a plain panel in the current style, it says what is
 * intended and what this page does not do, so no one reads it as the feature.
 */

const STEPS = [
  "You ask for a change, yourself or through the helper.",
  "A Hylla MCP tool changes the OpenUI description of that screen.",
  "Hylla redraws it. Undo puts the default back.",
];

const NOT_HERE = [
  "No OpenUI code runs on this page.",
  "No MCP tool is called, and no dependency is added.",
  "A still image cannot prove this. Only a running build can.",
];

export function OpenUiIntent() {
  return (
    <section
      aria-labelledby="demo-openui-title"
      className="flex h-full min-h-0 flex-col bg-background"
    >
      <div className="flex min-h-11 shrink-0 flex-wrap items-center gap-x-2 gap-y-1 border-b border-border/60 px-3 py-1">
        <HugeiconsIcon
          icon={PaintBoardIcon}
          size={16}
          strokeWidth={1.75}
          className="shrink-0 text-muted-foreground"
        />
        <h1 id="demo-openui-title" className="text-panel">
          Look and feel through OpenUI
        </h1>
        <span className="text-small text-muted-foreground">
          Intent only, not built
        </span>
      </div>
      <div className="min-h-0 flex-1 overflow-auto p-6">
        <div className="mx-auto flex w-full max-w-xl flex-col gap-4">
          <div className="rounded-lg border border-border bg-card p-4 text-card-foreground">
            <h2 className="text-section">Default</h2>
            <p className="mt-1 text-body">
              Hylla looks as it does today, as in every picture of this demo.
              Nothing changes unless you ask.
            </p>
          </div>
          <div className="rounded-lg border border-border bg-card p-4 text-card-foreground">
            <h2 className="text-section">Intended route</h2>
            <ol className="mt-2 flex list-decimal flex-col gap-1.5 pl-5 text-body">
              {STEPS.map((s) => (
                <li key={s}>{s}</li>
              ))}
            </ol>
          </div>
          <div className="rounded-lg border border-border bg-card p-4 text-card-foreground">
            <h2 className="text-section">Not on this page</h2>
            <ul className="mt-2 flex list-disc flex-col gap-1.5 pl-5 text-body text-muted-foreground">
              {NOT_HERE.map((s) => (
                <li key={s}>{s}</li>
              ))}
            </ul>
          </div>
        </div>
      </div>
    </section>
  );
}
