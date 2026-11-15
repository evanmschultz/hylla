import type { KanbanFreeCard } from "@/lib/hylla";
import type { Dispatch, SetStateAction } from "react";

/**
 * Moves sub-card `child` to `column` by `onMove`: marked moving while it is
 * on its way, and why it was not moved kept by it. Apart from the sub-card
 * list, so the React Compiler takes the list: it compiles no `finally`.
 */
export async function moveSubCard(
  onMove:
    | ((card: KanbanFreeCard, column: string) => Promise<boolean>)
    | undefined,
  setMoving: Dispatch<SetStateAction<ReadonlySet<string>>>,
  setFailures: Dispatch<SetStateAction<ReadonlyMap<string, string>>>,
  child: KanbanFreeCard,
  column: string,
): Promise<void> {
  if (onMove === undefined) return;
  const id = child.id;
  setMoving((s) => new Set(s).add(id));
  setFailures((f) => {
    const next = new Map(f);
    next.delete(id);
    return next;
  });
  const fail = (why: string) => setFailures((f) => new Map(f).set(id, why));
  try {
    if (!(await onMove(child, column)))
      fail("Card not moved. Its state has not changed.");
  } catch (error) {
    fail(error instanceof Error ? error.message : String(error));
  } finally {
    setMoving((s) => {
      const next = new Set(s);
      next.delete(id);
      return next;
    });
  }
}
