/**
 * "This should be in Hylla": one button, then an optional note and a Write
 * button. The server writes a line under "## Build into Hylla" in the md,
 * linked to the item or naming the option (server.py, /api/build).
 */

import { useEffect, useId, useRef, useState } from "react";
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
}

export function IntoHylla({ about, busy, onWrite, compact = false }: IntoHyllaProps): React.ReactElement {
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  const noteId = useId();
  const areaRef = useRef<HTMLTextAreaElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (open) areaRef.current?.focus();
  }, [open]);

  if (!open) {
    return (
      <Button
        ref={buttonRef}
        type="button"
        size={compact ? "xs" : "sm"}
        variant="outline"
        aria-label={`This should be in Hylla: ${about}`}
        onClick={() => setOpen(true)}
        className={cn(compact && "shrink-0")}
      >
        {compact ? "Into Hylla" : "This should be in Hylla"}
      </Button>
    );
  }

  const close = () => {
    setOpen(false);
    setNote("");
    window.requestAnimationFrame(() => buttonRef.current?.focus());
  };

  return (
    <form
      className="flex w-full flex-col gap-2 rounded-xl border-2 border-chain p-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (busy) return;
        void onWrite(note).then((ok) => {
          if (ok) close();
        });
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          close();
        }
      }}
    >
      <label htmlFor={noteId} className="text-xs font-medium">
        This should be in Hylla: {about}. What, or why? (optional)
      </label>
      <Textarea
        id={noteId}
        ref={areaRef}
        value={note}
        onChange={(e) => setNote(e.target.value)}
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
