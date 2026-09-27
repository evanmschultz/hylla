import { type ReactNode, useCallback } from "react";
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
  const adopt = useCallback(
    (el: HTMLDivElement | null) => {
      if (!el) return;
      const host = hostFor(id);
      el.appendChild(host);
      return () => {
        if (host.parentElement === el) el.removeChild(host);
      };
    },
    [id],
  );
  return (
    <div
      ref={adopt}
      data-view-slot={id}
      className={className ?? "relative h-full min-h-0 w-full"}
    />
  );
}
