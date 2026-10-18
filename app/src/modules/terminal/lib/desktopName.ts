import { onLinkStatus, onPairingEnd } from "@/lib/remote/linkStatus";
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

/** Views showing the name, told when it is learned or kept from before. */
const heard = new Set<(name: string | null) => void>();

function learn(name: string | null): void {
  known = name;
  for (const tell of [...heard]) tell(name);
}

export function desktopName(): Promise<string | null> {
  asked ??= invoke<string>("desktop_name").then(
    (name) => {
      const said =
        typeof name === "string" && name.trim() !== "" ? name.trim() : null;
      if (said !== null) learn(said);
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

/** The name already known, without asking. */
export function knownDesktopName(): string | null {
  return known;
}

/**
 * The name this device kept for its paired computer (DL-686 item 3), set
 * before anything draws, so the first screen already names it. The computer's
 * own answer, once it comes, replaces it.
 */
export function keepDesktopName(name: string | null): void {
  learn(name);
}

/** Forgets the answer: another computer, or a test case, follows. */
export function forgetDesktopName(): void {
  asked = null;
  learn(null);
}

// A pairing that ends takes its computer's name with it: the next computer
// is never called by the last one's name.
onPairingEnd(forgetDesktopName);

/**
 * The computer as every line on this device names it (DL-685 item 4): its own
 * name, said by it or kept from pairing (DL-686 item 3), else "your computer"
 * for a computer that never said it. `start`: the words open a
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
    const kept = (next: string | null) => {
      if (live) setName(next);
    };
    heard.add(kept);
    ask();
    // Each new link is a new chance to hear it: the computer may have been
    // updated, or its command list changed, since it last stayed silent.
    const off = onLinkStatus((status) => {
      if (status === "live") ask();
    });
    return () => {
      live = false;
      heard.delete(kept);
      off();
    };
  }, []);
  return name;
}

/**
 * The name as known now, never asked for: for a screen drawn while no link
 * may be dialled, such as the lock screen.
 */
export function useKnownDesktopName(): string | null {
  const [name, setName] = useState<string | null>(known);
  useEffect(() => {
    setName(known);
    heard.add(setName);
    return () => {
      heard.delete(setName);
    };
  }, []);
  return name;
}

/** Where a terminal runs, in the words every list uses. */
export function runsOn(computer: string | null): string {
  return `on ${computerWord(false, computer)}`;
}
