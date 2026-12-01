/**
 * The narrow band's bar: one slim row at the top of the graph with the search
 * box and one button per box. A button opens its box under the bar and
 * closes it again; Escape and a click outside close it too, and only one box
 * is open at a time. Nothing floats over the canvas until a person asks.
 */

import { Button } from "@/components/ui/button";
import {
  Activity01Icon,
  FileImportIcon,
  Folder01Icon,
  Idea01Icon,
  PaintBoardIcon,
} from "@hugeicons/core-free-icons";
import type { IconSvgElement } from "@hugeicons/react";
import { HugeiconsIcon } from "@hugeicons/react";
import * as React from "react";
import { type BarBox, barBoxId, useGraphBar } from "./graphLayout";
import { isComposingKey } from "./stage";

const BOXES: readonly {
  readonly box: BarBox;
  readonly name: string;
  readonly icon: IconSvgElement;
}[] = [
  { box: "artifacts", name: "Artifacts", icon: Folder01Icon },
  { box: "concepts", name: "Concepts", icon: Idea01Icon },
  { box: "status", name: "Graph status", icon: Activity01Icon },
  { box: "legend", name: "Colour legend", icon: PaintBoardIcon },
  { box: "ingest", name: "Ingest a repository", icon: FileImportIcon },
];

/** Marks a bar button, so a click on one is not a click outside its box. */
const TRIGGER = "data-graph-bar-trigger";

/**
 * Closes the open box on Escape, before the graph's own keys see it, and on
 * a press outside the box and the bar's buttons. Focus inside the box goes
 * back to its button.
 */
export function useBarDismiss(): void {
  const { open, setOpen } = useGraphBar();
  React.useEffect(() => {
    if (open === null) return;
    const box = (): HTMLElement | null =>
      document.getElementById(barBoxId(open));
    const close = (): void => {
      const element = box();
      const focusInside = element?.contains(document.activeElement) === true;
      setOpen(null);
      if (focusInside)
        document.querySelector<HTMLElement>(`[${TRIGGER}="${open}"]`)?.focus();
    };
    const onKey = (event: KeyboardEvent): void => {
      if (event.key !== "Escape" || isComposingKey(event)) return;
      event.preventDefault();
      event.stopPropagation();
      close();
    };
    const onPress = (event: PointerEvent): void => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      if (box()?.contains(target)) return;
      if (target.closest(`[${TRIGGER}]`) !== null) return;
      setOpen(null);
    };
    window.addEventListener("keydown", onKey, { capture: true });
    document.addEventListener("pointerdown", onPress, { capture: true });
    return () => {
      window.removeEventListener("keydown", onKey, { capture: true });
      document.removeEventListener("pointerdown", onPress, { capture: true });
    };
  }, [open, setOpen]);
}

/** The bar. `searchSlot` takes the element the search box is drawn into. */
export function GraphBar({
  searchSlot,
}: {
  searchSlot: (element: HTMLElement | null) => void;
}): React.ReactElement {
  const { open, setOpen } = useGraphBar();
  return (
    <div
      className="relative z-40 flex shrink-0 items-center gap-1 border-b border-border bg-background px-2 py-1"
      data-testid="graph-bar"
    >
      <div ref={searchSlot} className="flex min-w-0 flex-1" />
      <div role="toolbar" aria-label="Graph boxes" className="flex gap-1">
        {BOXES.map(({ box, name, icon }) => (
          <Button
            key={box}
            type="button"
            variant="ghost"
            size="icon"
            aria-label={name}
            title={name}
            aria-expanded={open === box}
            aria-controls={barBoxId(box)}
            onClick={() => setOpen(open === box ? null : box)}
            data-testid={`graph-bar-${box}`}
            {...{ [TRIGGER]: box }}
          >
            <HugeiconsIcon icon={icon} strokeWidth={1.75} aria-hidden="true" />
          </Button>
        ))}
      </div>
    </div>
  );
}
