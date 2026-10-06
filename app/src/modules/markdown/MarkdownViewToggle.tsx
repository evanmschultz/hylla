import { cn } from "@/lib/utils";

type Mode = "rendered" | "raw";

type Props = {
  mode: Mode;
  onChange: (mode: Mode) => void;
  renderedDisabled?: boolean;
  renderedHint?: string;
  /**
   * What is switched, said with the two choices. A screen with several
   * switches would otherwise read "Rendered, Raw" over and over, naming none.
   */
  label?: string;
  /**
   * `overlay` sits over the corner of a pane that fills its box; `inline`
   * sits in the flow, beside the text it switches.
   */
  placement?: "overlay" | "inline";
  /** Each choice at the size a finger presses (`--touch-target`). */
  touch?: boolean;
};

export function MarkdownViewToggle({
  mode,
  onChange,
  renderedDisabled,
  renderedHint,
  label = "Show Markdown as",
  placement = "overlay",
  touch = false,
}: Props) {
  // Inline, beside text, each choice is at least 24px each way (WCAG 2.5.8).
  // No colour fade: the choice shows the moment it is made, including in a
  // window behind others, where the app was seen still showing the old one.
  const choice = cn(
    "rounded-sm px-2 py-0.5 focus-visible:outline-2 focus-visible:outline-ring",
    placement === "inline" &&
      "inline-flex min-h-6 min-w-6 items-center justify-center",
    touch && "h-(--touch-target) min-w-(--touch-target)",
  );
  return (
    <fieldset
      data-markdown-view={mode}
      className={cn(
        "m-0 inline-flex min-w-0 items-center gap-0.5 rounded-md border border-border/60 p-0.5",
        placement === "overlay"
          ? "absolute right-3 top-3 z-10 bg-card/85 text-[0.6875rem] shadow-sm backdrop-blur"
          : "shrink-0 text-xs",
      )}
    >
      <legend className="sr-only">{label}</legend>
      <button
        type="button"
        aria-pressed={mode === "rendered"}
        onClick={() => onChange("rendered")}
        disabled={renderedDisabled}
        title={renderedDisabled ? renderedHint : undefined}
        className={cn(
          choice,
          mode === "rendered"
            ? "bg-accent text-foreground"
            : "text-muted-foreground hover:text-foreground",
          renderedDisabled &&
            "cursor-not-allowed opacity-40 hover:text-muted-foreground",
        )}
      >
        Rendered
      </button>
      <button
        type="button"
        aria-pressed={mode === "raw"}
        onClick={() => onChange("raw")}
        className={cn(
          choice,
          mode === "raw"
            ? "bg-accent text-foreground"
            : "text-muted-foreground hover:text-foreground",
        )}
      >
        Raw
      </button>
    </fieldset>
  );
}
