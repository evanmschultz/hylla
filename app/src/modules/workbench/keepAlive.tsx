import { createContext, type ReactNode, useCallback, useContext } from "react";
import { createPortal } from "react-dom";

/**
 * One live instance per view, wherever it is shown. The view renders into a
 * node of its own, and whichever {@link ViewSlot} is mounted adopts that node.
 * Moving a view between a sidebar and the main area moves the node, never the
 * React tree, so nothing reloads and nothing typed or selected is lost.
 *
 * A portal straight into the slot would not do this: React remounts a portal
 * whose container changes.
 */
const hosts = new Map<string, HTMLDivElement>();
const displacedFocus = new WeakMap<HTMLDivElement, HTMLElement>();

/** A temporary full-width slot owns this view instead of its docked slot. */
export const DisplacedView = createContext<string | null>(null);

function hostFor(id: string): HTMLDivElement {
  let host = hosts.get(id);
  if (!host) {
    host = document.createElement("div");
    host.className = "absolute inset-0";
    host.dataset.keptView = id;
    hosts.set(id, host);
  }
  return host;
}

/** Keeps `children` alive for view `id`, shown wherever its slot is mounted. */
export function KeptView({
  id,
  children,
}: {
  id: string;
  children: ReactNode;
}) {
  return createPortal(children, hostFor(id), id);
}

/** Where view `id` shows. Only one slot per view should be mounted at a time. */
export function ViewSlot({
  id,
  className,
}: {
  id: string;
  className?: string;
}) {
  const displaced = useContext(DisplacedView) === id;
  const adopt = useCallback(
    (el: HTMLDivElement | null) => {
      if (!el || displaced) return;
      const host = hostFor(id);
      const active = document.activeElement;
      const restoreFocus =
        active instanceof HTMLElement && host.contains(active)
          ? active
          : active === null || active === document.body
            ? displacedFocus.get(host)
            : undefined;
      el.appendChild(host);
      if (restoreFocus !== undefined && host.contains(restoreFocus))
        restoreFocus.focus({ preventScroll: true });
      displacedFocus.delete(host);
      return () => {
        if (host.parentElement === el) {
          const focused = document.activeElement;
          if (focused instanceof HTMLElement && host.contains(focused))
            displacedFocus.set(host, focused);
          el.removeChild(host);
        }
      };
    },
    [id, displaced],
  );
  return (
    <div
      ref={adopt}
      data-view-slot={id}
      className={className ?? "relative h-full min-h-0 w-full"}
    />
  );
}
