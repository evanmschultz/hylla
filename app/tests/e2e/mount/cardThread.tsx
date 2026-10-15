/**
 * An open card from the board's light list, whose thread this device never
 * saved, on a device the computer removed. The phone build's page needs a
 * saved board from a paired computer to open a card at all, so this mounts
 * the same card view with the same card: everything drawn is the view's own.
 *
 * Served by Vite as source, as `compose.tsx` is.
 */
import { KanbanCardDetail } from "@/features/kanban/KanbanCardDetail";
import { createHyllaClient, type KanbanFreeCard } from "@/lib/hylla";
import { setLinkRemoved } from "@/lib/remote/linkStatus";
import { createRoot } from "react-dom/client";

/** As the board list holds a card: its thread's texts not read. */
const LIGHT: KanbanFreeCard = {
  id: "hylla.work@main/card/e2e-thread-unsaved",
  title: "Backlog card",
  column: "backlog",
  branch: null,
  body: "A second test card, in Backlog.",
  version: "v1",
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  thread_held: false,
};

export function mountCardThread(): void {
  setLinkRemoved(true);
  const host = document.createElement("div");
  host.setAttribute("data-testid", "card-host");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    display: "flex",
    flexDirection: "column",
    background: "var(--background)",
  });
  document.body.append(host);
  const nothing = () => {};
  createRoot(host).render(
    <KanbanCardDetail
      card={LIGHT}
      client={createHyllaClient({ transport: { kind: "tauri" } })}
      onAnswered={nothing}
      onClose={nothing}
      onDeleted={nothing}
      onArchived={nothing}
      onMoved={nothing}
    />,
  );
}
