import { computerWord } from "@/modules/terminal/lib/desktopName";
import { type Glance, watchGlance } from "@/modules/terminal/lib/terminalOwner";
import { useEffect, useState } from "react";
import { whoHasIt } from "./lib/desktopSession";

/**
 * Who is in a terminal, in the words a list row carries, or null where nobody
 * else is and it is not this reader's either. `computer` is the computer's own
 * name, or null where it has not said.
 */
export function glanceWords(
  glance: Glance | null,
  computer: string | null,
): string | null {
  if (glance === null || glance.kind === "free") return null;
  if (glance.kind === "mine") return "Yours";
  const who =
    glance.device === null
      ? computerWord(true, computer)
      : whoHasIt(glance.device);
  return glance.typing ? `${who} is typing` : `${who} has control`;
}

/** The terminal `pty` at a glance; null before the computer has said. */
export function useGlance(pty: number | null): Glance | null {
  const [glance, setGlance] = useState<Glance | null>(null);
  useEffect(() => {
    setGlance(null);
    if (pty === null) return;
    return watchGlance(pty, setGlance);
  }, [pty]);
  return glance;
}

/**
 * One line under a terminal's name saying who is in it. Green for the
 * reader's own, amber for someone else's: the colour repeats the words and
 * never stands in for them.
 */
export function SessionWord({
  pty,
  computer,
}: {
  pty: number | null;
  computer: string | null;
}) {
  const glance = useGlance(pty);
  const words = glanceWords(glance, computer);
  if (words === null) return null;
  const mine = glance?.kind === "mine";
  return (
    <span
      data-testid="session-word"
      data-held={mine ? "me" : "them"}
      className="inline-flex items-center gap-1.5"
    >
      <span
        aria-hidden="true"
        className={
          mine
            ? "size-1.5 shrink-0 rounded-full bg-emerald-500"
            : "size-1.5 shrink-0 rounded-full bg-amber-500"
        }
      />
      {words}
    </span>
  );
}
