/**
 * The graph bar's packages switch. Package and lock file nodes are background
 * kinds: they stay in the graph so the dependency chain can be walked, and
 * stay off the map until a person turns this on. Its words say the state,
 * in sight and to a screen reader, which also hears the switch's state; Space
 * toggles it, as every switch does.
 */

import { Switch } from "@/components/ui/switch";
import * as React from "react";

export type GraphPackages = "hidden" | "shown";

/** Each state's words: beside the switch, as its name to a screen reader, and
 * as a failure to keep the choice says them. */
export const GRAPH_PACKAGES_LABEL: Readonly<Record<GraphPackages, string>> = {
  hidden: "Packages in background",
  shown: "Packages in front",
};

export const isGraphPackages = (value: unknown): value is GraphPackages =>
  value === "hidden" || value === "shown";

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
        aria-label={GRAPH_PACKAGES_LABEL[value]}
        data-testid="graph-packages-switch"
      />
      {/* Wrap the words on touch screens so the adjacent kind filter can
          still show its selection beside the layout buttons. */}
      <span className={touch ? "max-w-24" : undefined}>
        {GRAPH_PACKAGES_LABEL[value]}
      </span>
    </label>
  );
}
