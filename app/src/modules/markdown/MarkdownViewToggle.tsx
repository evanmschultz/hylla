import { cn } from "@/lib/utils";
import CodeIcon from "@hugeicons/core-free-icons/CodeIcon";
import ViewIcon from "@hugeicons/core-free-icons/ViewIcon";
import { HugeiconsIcon } from "@hugeicons/react";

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
  /** Where it sits in the flow of its pane: its margins and alignment. */
  className?: string;
  /**
   * Each choice an icon, named by its word: for a line with no room for the
   * words, such as a text box's label line at the smallest window, where a
   * second line would take the room the box and Send need.
   */
  compact?: boolean;
};

const CHOICES = {
  rendered: { word: "Rendered", icon: ViewIcon },
  raw: { word: "Raw", icon: CodeIcon },
} as const;

export function MarkdownViewToggle({
  mode,
  onChange,
  renderedDisabled,
  renderedHint,
  label = "Show Markdown as",
  placement = "overlay",
  touch = false,
  compact = false,
  className,
}: Props) {
  // Inline, beside text, each choice is at least 24px each way (WCAG 2.5.8).
  // No colour fade: the choice shows the moment it is made, including in a
  // window behind others, where the app was seen still showing the old one.
  const choice = cn(
    "rounded-sm focus-visible:outline-2 focus-visible:outline-ring",
    compact ? "p-0.5" : "px-2 py-0.5",
    placement === "inline" &&
      "inline-flex min-h-6 min-w-6 items-center justify-center",
    touch && "h-(--touch-target) min-w-(--touch-target)",
  );
  // Compact, the word is the choice's name and its tooltip.
  const face = (which: keyof typeof CHOICES) =>
    compact ? (
      <HugeiconsIcon
        icon={CHOICES[which].icon}
        strokeWidth={2}
        className="size-4"
        aria-hidden="true"
      />
    ) : (
      CHOICES[which].word
    );
  const named = (which: keyof typeof CHOICES) =>
    compact
      ? { "aria-label": CHOICES[which].word, title: CHOICES[which].word }
      : {};
  return (
    <fieldset
      data-markdown-view={mode}
      className={cn(
        "m-0 inline-flex min-w-0 items-center gap-0.5 rounded-md border border-border/60 p-0.5",
        placement === "overlay"
          ? "absolute right-3 top-3 z-10 bg-card/85 text-label shadow-sm backdrop-blur"
          : "shrink-0 text-label",
        // No frame round the choices, and laid out no taller than the words
        // beside it, the choices' own size reaching into the room round the
        // line: taller, the line pushed a new card's box down from the label
        // naming it. The chosen one's fill still says which it is.
        compact && "-my-1 border-0 p-0",
        className,
      )}
    >
      <legend className="sr-only">{label}</legend>
      <button
        type="button"
        aria-pressed={mode === "rendered"}
        onClick={() => onChange("rendered")}
        disabled={renderedDisabled}
        {...named("rendered")}
        title={renderedDisabled ? renderedHint : named("rendered").title}
        className={cn(
          choice,
          mode === "rendered"
            ? "bg-accent text-foreground"
            : "text-muted-foreground hover:text-foreground",
          renderedDisabled &&
            "cursor-not-allowed opacity-40 hover:text-muted-foreground",
        )}
      >
        {face("rendered")}
      </button>
      <button
        type="button"
        aria-pressed={mode === "raw"}
        onClick={() => onChange("raw")}
        {...named("raw")}
        className={cn(
          choice,
          mode === "raw"
            ? "bg-accent text-foreground"
            : "text-muted-foreground hover:text-foreground",
        )}
      >
        {face("raw")}
      </button>
    </fieldset>
  );
}
