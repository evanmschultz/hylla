/**
 * "This should be in Hylla": one button, then an optional note and a Write
 * button. The server writes a line under "## Build into Hylla" in the md,
 * linked to the item or naming the option (server.py, /api/build).
 */

import { useEffect, useId, useRef } from "react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";

export interface IntoHyllaProps {
  /** What the line is about, for the screen reader: "F3" or "Highlight depth". */
  about: string;
  busy: boolean;
  /** Writes the line; resolves true when it is in the md. */
  onWrite: (note: string) => Promise<boolean>;
  /** A small button for the options panel's rows. */
  compact?: boolean;
  /**
   * The note kept by the caller (null: the form is closed), so it outlives
   * this button being drawn again elsewhere or folded away with its panel.
   */
  note: string | null;
  /** A new note, or a function of the note as kept when the change lands. */
  onNote: (change: string | null | ((now: string | null) => string | null)) => void;
}

export function IntoHylla({ about, busy, onWrite, compact = false, note: held, onNote: setHeld }: IntoHyllaProps): React.ReactElement {
  const open = held !== null;
  const note = held ?? "";
  const noteId = useId();
  const areaRef = useRef<HTMLTextAreaElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  /** Focus moves to the note only when the user opens it, never when a kept note is drawn again. */
  const focusNext = useRef(false);

  useEffect(() => {
    if (open && focusNext.current) {
      focusNext.current = false;
      areaRef.current?.focus();
    }
  }, [open]);

  if (!open) {
    return (
      <Button
        ref={buttonRef}
        type="button"
        size={compact ? "xs" : "sm"}
        variant="outline"
        aria-label={`This should be in Hylla: ${about}`}
        onClick={() => {
          focusNext.current = true;
          setHeld("");
        }}
        className={cn(compact && "shrink-0")}
      >
        {compact ? "Into Hylla" : "This should be in Hylla"}
      </Button>
    );
  }

  const close = () => {
    setHeld(null);
    window.requestAnimationFrame(() => buttonRef.current?.focus());
  };

  return (
    <form
      className="flex w-full flex-col gap-2 rounded-xl border-2 border-chain p-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (busy) return;
        const sent = note;
        void onWrite(sent).then((ok) => {
          if (!ok) return;
          // Words typed while the line was being written were not in it: they
          // stay, unsent. Read from the kept note as it is now, not this render's.
          setHeld((now) => {
            const n = now ?? "";
            const rest = n.startsWith(sent) ? n.slice(sent.length).trimStart() : n;
            return rest === "" ? null : rest;
          });
          window.requestAnimationFrame(() => buttonRef.current?.focus());
        });
      }}
      // No Esc here: in the note, Esc does nothing, as in the comment box; on the
      // form's buttons it steps back like anywhere else. Only Cancel throws the
      // note away, so a stray Esc never loses typed words.
    >
      <label htmlFor={noteId} className="text-xs font-medium">
        This should be in Hylla: {about}. What, or why? (optional)
      </label>
      <Textarea
        id={noteId}
        ref={areaRef}
        value={note}
        onChange={(e) => setHeld(e.target.value)}
        placeholder="Written under “Build into Hylla” at the end of the md"
        className="border-muted-foreground/50"
      />
      <div className="flex gap-2">
        <Button type="submit" size="sm" inactive={busy}>
          Write it
        </Button>
        <Button type="button" size="sm" variant="ghost" onClick={close}>
          Cancel
        </Button>
      </div>
    </form>
  );
}
