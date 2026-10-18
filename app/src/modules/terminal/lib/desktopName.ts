import { onLinkStatus } from "@/lib/remote/linkStatus";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

/**
 * The name of the computer the terminals run on, as that computer reports it.
 * A terminal never runs on the phone, so every terminal is listed under this.
 *
 * Null while unanswered and when the computer does not answer — an older
 * build, or a command list that does not declare `desktop_name` — so a name is
 * never made up for it.
 */
let asked: Promise<string | null> | null = null;
/** The answer once it came, for words built where no hook can wait for it. */
let known: string | null = null;

export function desktopName(): Promise<string | null> {
  asked ??= invoke<string>("desktop_name").then(
    (name) => {
      const said =
        typeof name === "string" && name.trim() !== "" ? name.trim() : null;
      if (said !== null) known = said;
      return said;
    },
    () => {
      // A link that was down must not settle the answer for the session.
      asked = null;
      return null;
    },
  );
  return asked;
}

/** Test seam: forget the answer between cases. */
export function forgetDesktopName(): void {
  asked = null;
  known = null;
}

/**
 * The computer as every line on this device names it (DL-685 item 4): its own
 * name once it has said it, else "your computer". `start`: the words open a
 * sentence. Lists, covers, refusals and notices all read this, so one
 * computer is never two names on one screen.
 */
export function computerWord(
  start = false,
  computer: string | null = null,
): string {
  const name = computer ?? known;
  if (name !== null) return name;
  return start ? "Your computer" : "your computer";
}

export function useDesktopName(): string | null {
  const [name, setName] = useState<string | null>(known);
  useEffect(() => {
    let live = true;
    const ask = () =>
      void desktopName().then((answer) => {
        if (live && answer !== null) setName(answer);
      });
    ask();
    // Each new link is a new chance to hear it: the computer may have been
    // updated, or its command list changed, since it last stayed silent.
    const off = onLinkStatus((status) => {
      if (status === "live") ask();
    });
    return () => {
      live = false;
      off();
    };
  }, []);
  return name;
}

/** Where a terminal runs, in the words every list uses. */
export function runsOn(computer: string | null): string {
  return `on ${computerWord(false, computer)}`;
}
