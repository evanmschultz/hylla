import { Button } from "@/components/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import { ArrowRight01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";

type Props = {
  onOpenGraph: () => void;
  onOpenTerminal: () => void;
};

/**
 * The first screen a fresh profile lands on.
 *
 * RULE ZERO IS THE SPEC: one idea per line, nothing longer than a line before
 * the first action, and the rest behind a disclosure. `text-muted-foreground`
 * sits on the plain background here and nowhere tinted — measured 4.61:1 light
 * and 8.07:1 dark, where the same token over `bg-accent` is 4.13:1.
 */
export function HomePane({ onOpenGraph, onOpenTerminal }: Props) {
  return (
    <section
      aria-labelledby="home-title"
      data-testid="home-pane"
      className="@container flex h-full w-full items-center justify-center overflow-auto bg-background p-4 sm:p-6"
    >
      <div className="flex w-full min-w-0 max-w-md flex-col items-start gap-6">
        <img
          src="/logo.png"
          alt=""
          draggable={false}
          className="size-14 rounded-2xl"
        />

        <div className="flex flex-col gap-2">
          <h1
            id="home-title"
            className="text-2xl font-semibold tracking-tight text-foreground"
          >
            Hylla
          </h1>
          <p className="text-[0.9375rem] leading-relaxed text-muted-foreground">
            Your code and docs, as a graph you can search.
          </p>
        </div>

        {/* Stacked and full-width until there is room for a row: at 375 the
            workspace pane is a 113-154px column beside the docked sidebar,
            whose width the user's own setting decides.

            `whitespace-normal` + `h-auto` because the button base is
            `whitespace-nowrap`: the button obeys the column and shrinks, but a
            nowrap label does not, so it spills past the button that owns it and
            is cut off at the pane edge. `min-h-10` keeps the size-lg height
            wherever the label still fits on one line. */}
        <div className="flex w-full min-w-0 flex-col gap-2 @sm:w-auto @sm:flex-row">
          <Button
            size="lg"
            className="h-auto min-h-10 w-full min-w-0 whitespace-normal py-2 @sm:w-auto"
            onClick={onOpenGraph}
          >
            Open the graph
          </Button>
          <Button
            size="lg"
            variant="outline"
            className="h-auto min-h-10 w-full min-w-0 whitespace-normal py-2 @sm:w-auto"
            onClick={onOpenTerminal}
          >
            Open a terminal
          </Button>
        </div>

        <Collapsible className="w-full">
          <CollapsibleTrigger className="group flex items-center gap-1.5 rounded-md py-1 text-sm text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/30">
            <HugeiconsIcon
              icon={ArrowRight01Icon}
              size={16}
              strokeWidth={1.75}
              className="transition-transform group-data-[state=open]:rotate-90"
            />
            What can I do here?
          </CollapsibleTrigger>
          <CollapsibleContent>
            <ul className="mt-2 flex list-none flex-col gap-2 pl-[22px] text-sm leading-relaxed text-muted-foreground">
              <li>Add a project from the graph, by its folder path.</li>
              <li>Search it by meaning, not only by text.</li>
              <li>Run commands and agents in the terminal.</li>
            </ul>
          </CollapsibleContent>
        </Collapsible>
      </div>
    </section>
  );
}
