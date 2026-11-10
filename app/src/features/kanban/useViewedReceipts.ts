import type { HyllaClient } from "@/lib/hylla";
import { useLayoutEffect, useRef } from "react";
import type { DetailCard } from "./KanbanCardDetail";
import { currentName, type Aliases } from "./recipients";

/** Receipt targets are bodies, not their folded headings or prefetched data. */
export function useViewedReceipts(
  card: DetailCard | null,
  root: HTMLElement | null,
  client: HyllaClient,
  person: string | null,
  aliases: Aliases,
  enabled: boolean,
  failed: (message: string) => void,
): void {
  const receipts = useRef({
    reported: new Set<string>(),
    inFlight: new Set<string>(),
    active: false,
  });
  const onFailure = useRef(failed);
  onFailure.current = failed;
  useLayoutEffect(() => {
    const state = {
      reported: new Set<string>(),
      inFlight: new Set<string>(),
      active: true,
    };
    receipts.current = state;
    return () => {
      state.active = false;
    };
  }, [card?.id, person]);
  useLayoutEffect(() => {
    if (
      !enabled ||
      card === null ||
      root === null ||
      person === null ||
      typeof IntersectionObserver === "undefined"
    )
      return;
    const state = receipts.current;
    const items = [
      card,
      ...card.comments,
      ...card.questions.flatMap((q) => [q, ...q.answers]),
    ];
    const eligible = new Set(
      items
        .filter(
          (item) =>
            "to" in item &&
            item.to?.some(
              (name) =>
                currentName(name, { aliases }) ===
                currentName(person, { aliases }),
            ),
        )
        .map((item) => item.id),
    );
    let live = true;
    let scheduled = false;
    const pending = new Map<string, Element>();
    const visible = new Map<string, Element>();
    const attempted = new Set<string>();
    const exposed = (target: Element): boolean =>
      target.isConnected &&
      root.contains(target) &&
      target.closest("[hidden], [aria-hidden='true']") === null;
    const flush = (): void => {
      scheduled = false;
      if (!live || document.visibilityState !== "visible") {
        pending.clear();
        return;
      }
      const ids = [...pending]
        .filter(
          ([id, target]) =>
            exposed(target) &&
            !state.reported.has(id) &&
            !state.inFlight.has(id) &&
            !attempted.has(id),
        )
        .map(([id]) => id);
      pending.clear();
      if (ids.length === 0) return;
      for (const id of ids) {
        state.inFlight.add(id);
        attempted.add(id);
      }
      void client.kanbanCardViewed({ card_id: card.id, item_ids: ids }).then(
        (result) => {
          for (const id of ids) {
            state.inFlight.delete(id);
            if (result.received.includes(id)) state.reported.add(id);
          }
        },
        (error: unknown) => {
          for (const id of ids) state.inFlight.delete(id);
          if (state.active)
            onFailure.current(`Could not save Received: ${String(error)}`);
        },
      );
    };
    const queue = (id: string, target: Element): void => {
      if (
        !eligible.has(id) ||
        !exposed(target) ||
        document.visibilityState !== "visible"
      )
        return;
      pending.set(id, target);
      if (!scheduled) {
        scheduled = true;
        queueMicrotask(flush);
      }
    };
    const observer = new IntersectionObserver(
      (entries) => {
        if (!live) return;
        for (const entry of entries) {
          const id = entry.target.getAttribute("data-receipt-body");
          if (id === null) continue;
          if (entry.isIntersecting && exposed(entry.target)) {
            visible.set(id, entry.target);
            queue(id, entry.target);
          } else {
            visible.delete(id);
            pending.delete(id);
            attempted.delete(id);
          }
        }
      },
      { root },
    );
    const observed = new Set<Element>();
    const watch = (): void => {
      for (const target of root.querySelectorAll("[data-receipt-body]")) {
        if (!observed.has(target)) {
          observed.add(target);
          observer.observe(target);
        }
      }
      for (const [id, target] of visible) {
        if (!exposed(target)) {
          visible.delete(id);
          pending.delete(id);
          attempted.delete(id);
        }
      }
    };
    const mutations = new MutationObserver(watch);
    mutations.observe(root, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["hidden", "aria-hidden", "data-receipt-body"],
    });
    const visibility = (): void => {
      pending.clear();
      attempted.clear();
      if (document.visibilityState === "visible") {
        // Ask the browser for fresh geometry after a hidden document returns.
        visible.clear();
        for (const target of observed) {
          observer.unobserve(target);
          observer.observe(target);
        }
      }
    };
    document.addEventListener("visibilitychange", visibility);
    watch();
    return () => {
      live = false;
      pending.clear();
      observer.disconnect();
      mutations.disconnect();
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [card, root, client, person, aliases, enabled]);
}
