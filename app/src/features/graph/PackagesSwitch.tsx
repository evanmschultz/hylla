/**
 * The graph bar's packages switch. Package and lock file nodes are background
 * kinds: they stay in the graph so the dependency chain can be walked, and
 * stay off the map until a person turns this on. A switch a screen reader
 * hears by its full name, with its state; Space toggles it, as every switch
 * does.
 */

import { Switch } from "@/components/ui/switch";
import * as React from "react";

export type GraphPackages = "hidden" | "shown";

/** Each state's words, as a failure to keep the choice says them. */
export const GRAPH_PACKAGES_LABEL: Readonly<Record<GraphPackages, string>> = {
  hidden: "Packages hidden",
  shown: "Packages shown",
};

export const isGraphPackages = (value: unknown): value is GraphPackages =>
  value === "hidden" || value === "shown";

/** The words in sight beside the switch. */
export const PACKAGES_WORD = "Packages";

/** The switch's name, read by a screen reader. */
export const PACKAGES_NAME = "Show packages and lock files";

export function PackagesSwitch({
  value,
  onChange,
  touch,
}: {
  readonly value: GraphPackages;
  readonly onChange: (next: GraphPackages) => void;
  /** A control a finger presses: 44 px high at least. */
  readonly touch: boolean;
}): React.ReactElement {
  const id = React.useId();
  return (
    <label
      htmlFor={id}
      className={`flex shrink-0 items-center gap-2 text-label ${touch ? "min-h-(--touch-target)" : "min-h-8"}`}
      data-testid="graph-packages"
    >
      <Switch
        id={id}
        checked={value === "shown"}
        onCheckedChange={(on) => onChange(on ? "shown" : "hidden")}
        aria-label={PACKAGES_NAME}
        data-testid="graph-packages-switch"
      />
      {PACKAGES_WORD}
    </label>
  );
}
