import { toast } from "sonner";

/**
 * A desktop event this window asked to hear and was refused: which one, and
 * what the person loses while it is not heard.
 */
export class ListenRefused extends Error {
  override readonly name = "ListenRefused";

  constructor(
    /** The event refused, as the desktop names it. */
    readonly event: string,
    /** What is not heard, as the console line says it. */
    readonly unheard: string,
    /** What the person loses, in their words. */
    readonly loss: { title: string; body: string },
    /** The refusal itself, as the desktop gave it. */
    readonly reason: unknown,
  ) {
    super(
      `${unheard}: ${reason instanceof Error ? reason.message : String(reason)}`,
    );
  }
}

/**
 * Says a refused listen where the person sees it, and on the console. A
 * refusal only the console hears is one nobody sees. The notice stays until
 * closed, one per event, so a refusal repeated per terminal replaces itself.
 */
export function sayListenRefused(refused: ListenRefused): void {
  console.error(`[hylla] ${refused.unheard}:`, refused.reason);
  toast.error(refused.loss.title, {
    id: `listen-refused:${refused.event}`,
    description: refused.loss.body,
    duration: Number.POSITIVE_INFINITY,
    closeButton: true,
  });
}
