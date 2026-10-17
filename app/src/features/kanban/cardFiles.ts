/** A card's files, in the order the card shows them. */

import type {
  KanbanAttachment,
  KanbanEntry,
  KanbanQuestion,
} from "@/lib/hylla";

/** Every file a card holds: its own, and every question's and entry's. */
export function everyFile(card: {
  attachments?: KanbanAttachment[];
  comments: KanbanEntry[];
  questions: KanbanQuestion[];
  outcomes: KanbanEntry[];
}): KanbanAttachment[] {
  return [
    ...(card.attachments ?? []),
    ...card.questions.flatMap((q) => [
      ...(q.attachments ?? []),
      ...q.answers.flatMap((a) => a.attachments ?? []),
    ]),
    ...card.comments.flatMap((c) => c.attachments ?? []),
    ...card.outcomes.flatMap((o) => o.attachments ?? []),
  ];
}

/**
 * Of `files`, the ones the card shows under `root`, in the order it shows
 * them, each once: the order the person sees is the order a swipe follows
 * (DL-662).
 */
export function filesAsListed(
  root: Element | null,
  files: readonly KanbanAttachment[],
): KanbanAttachment[] {
  if (root === null) return [];
  const byId = new Map(files.map((f) => [f.attachment_id, f]));
  const listed: KanbanAttachment[] = [];
  const seen = new Set<string>();
  for (const el of root.querySelectorAll<HTMLElement>("[data-file-id]")) {
    const id = el.dataset.fileId;
    const file = id === undefined ? undefined : byId.get(id);
    if (file === undefined || seen.has(file.attachment_id)) continue;
    seen.add(file.attachment_id);
    listed.push(file);
  }
  return listed;
}
