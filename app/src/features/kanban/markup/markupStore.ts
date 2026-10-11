/**
 * The phone's marked copies not yet sent, and the one whose "What should
 * change?" sheet is open. Read from the phone at launch, so a copy left by a
 * kill is offered again: "Unsent markup: Send or Discard".
 */

import type { HyllaClient, KanbanAttachment } from "@/lib/hylla";
import { create } from "zustand";
import { newKey } from "../Composer";
import {
  discardMarkup,
  openMarkup,
  type PhoneMarkup,
  pendingMarkups,
  stageMarkup,
} from "./phoneMarkup";

/** Where opening a file for markup stands. */
export type MarkupStep =
  | { kind: "idle" }
  | { kind: "reading"; cardId: string; fileName: string }
  | { kind: "viewing"; cardId: string; fileName: string }
  | { kind: "failed"; cardId: string; fileName: string; message: string };

interface MarkupStore {
  /** Markups holding a copy not yet sent, oldest first. */
  pending: PhoneMarkup[];
  /** The markup whose sheet is open, by id. */
  sending: string | null;
  step: MarkupStep;
  /** Reads what the phone keeps, as at launch. */
  load: () => Promise<void>;
  /**
   * Opens `a`, a file on card `cardId`, in Apple's viewer; the sheet opens
   * after if the person saved a copy.
   */
  begin: (
    client: HyllaClient,
    cardId: string,
    a: KanbanAttachment,
  ) => Promise<void>;
  /** Opens the sheet for a kept markup. */
  resume: (id: string) => void;
  /** Closes the sheet; the markup stays kept until sent or discarded. */
  later: () => void;
  /** The markup was sent, or the person threw it away: forgotten everywhere. */
  forget: (id: string) => Promise<void>;
  /** Puts away what a failed open said. */
  dismiss: () => void;
}

function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export const useMarkupStore = create<MarkupStore>((set, get) => ({
  pending: [],
  sending: null,
  step: { kind: "idle" },
  load: async () => {
    const pending = await pendingMarkups();
    set({ pending });
  },
  begin: async (client, cardId, a) => {
    if (get().step.kind === "reading" || get().step.kind === "viewing") return;
    const fileName = a.file_name;
    set({ step: { kind: "reading", cardId, fileName } });
    let id: string | null = null;
    try {
      // The file crosses from the desktop once, by id, as any card file does.
      const bytes = await client.attachmentRead(a.attachment_id, a.size);
      id = newKey();
      await stageMarkup(id, cardId, a, bytes);
      set({ step: { kind: "viewing", cardId, fileName } });
      const done = await openMarkup(id);
      if (done.copies.length === 0) {
        await discardMarkup(id);
        set({ step: { kind: "idle" } });
        return;
      }
      set((s) => ({
        pending: [...s.pending.filter((m) => m.id !== done.id), done],
        sending: done.id,
        step: { kind: "idle" },
      }));
    } catch (e) {
      // A copy saved before the failure is kept on the phone and offered.
      const kept = await pendingMarkups().catch(() => get().pending);
      set({
        pending: kept,
        sending: id !== null && kept.some((m) => m.id === id) ? id : null,
        step: { kind: "failed", cardId, fileName, message: messageOf(e) },
      });
    }
  },
  resume: (id) => set({ sending: id }),
  later: () => set({ sending: null }),
  forget: async (id) => {
    await discardMarkup(id);
    set((s) => ({
      pending: s.pending.filter((m) => m.id !== id),
      sending: s.sending === id ? null : s.sending,
    }));
  },
  dismiss: () => set({ step: { kind: "idle" } }),
}));
