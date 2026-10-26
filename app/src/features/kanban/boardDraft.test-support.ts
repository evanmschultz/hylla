import type { DraftTarget, KanbanDraft, LinkRequest } from "@/lib/hylla";

/**
 * The desktop's draft store as a test's desktop answers it, keeping the rule
 * `hylla_work`'s own (`crates/hylla-work/tests/drafts.rs` proves it on a real
 * `work.db`): a save or removal names the version it was read at, and one
 * another device overtook is answered `stale` with what is there now.
 */
export class DraftBoard {
  private readonly kept = new Map<string, KanbanDraft>();
  private next = 0;
  /** Set to make every call fail as a dropped link does. */
  away = false;

  private static key(t: DraftTarget): string {
    return `${t.card_id}|${t.question_id ?? ""}`;
  }

  private check(): void {
    if (this.away) throw new Error("the link to the computer is down");
  }

  /** What another device saved, as if it saved it just now. */
  put(
    target: DraftTarget,
    text: string,
    to: string[] = [],
    links: LinkRequest[] = [],
  ): KanbanDraft {
    const draft: KanbanDraft = {
      ...target,
      text,
      to,
      // The desktop leaves out a draft's links when it has none.
      ...(links.length > 0 ? { links } : {}),
      version: `v${++this.next}`,
      at: new Date(Date.UTC(2026, 9, 26, 12, 0, this.next)).toISOString(),
    };
    this.kept.set(DraftBoard.key(target), draft);
    return draft;
  }

  /** The draft kept for `target`, or undefined. */
  read(target: DraftTarget): KanbanDraft | undefined {
    return this.kept.get(DraftBoard.key(target));
  }

  /** The three commands, as `desktop()` takes answers. */
  answers(): Record<string, (args: Record<string, unknown>) => unknown> {
    const target = (r: Record<string, unknown>): DraftTarget => ({
      card_id: r.card_id as string,
      ...(typeof r.question_id === "string"
        ? { question_id: r.question_id }
        : {}),
    });
    return {
      hylla_draft_get: ({ request }) => {
        this.check();
        return this.read(target(request as Record<string, unknown>)) ?? null;
      },
      hylla_draft_save: ({ request }) => {
        this.check();
        const r = request as Record<string, unknown>;
        const t = target(r);
        const now = this.read(t);
        if ((r.base ?? null) !== (now?.version ?? null)) {
          return now === undefined
            ? { outcome: "stale" }
            : { outcome: "stale", current: now };
        }
        return {
          outcome: "saved",
          draft: this.put(
            t,
            r.text as string,
            (r.to as string[]) ?? [],
            (r.links as LinkRequest[]) ?? [],
          ),
        };
      },
      hylla_draft_clear: ({ request }) => {
        this.check();
        const r = request as Record<string, unknown>;
        const t = target(r);
        const now = this.read(t);
        if (now === undefined) return { outcome: "cleared" };
        if (now.version !== r.base) return { outcome: "stale", current: now };
        this.kept.delete(DraftBoard.key(t));
        return { outcome: "cleared" };
      },
    };
  }
}
