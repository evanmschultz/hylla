import {
  desktopName,
  keepDesktopName,
  knownDesktopName,
} from "@/modules/terminal/lib/desktopName";
import { phoneStore } from "./phoneStore";

/**
 * The paired computer's own name, kept on this device by its fingerprint
 * (DL-686 item 3). The lock screen and the first screen after a launch show
 * before any link is up, and the computer's name only comes over one, so it
 * is kept from the first time the computer said it.
 */
const KEY = "computer_names";

type Names = Record<string, string>;

async function names(): Promise<Names> {
  const kept = await phoneStore().get<unknown>(KEY);
  if (typeof kept !== "object" || kept === null) return {};
  return Object.fromEntries(
    Object.entries(kept).filter(
      (e): e is [string, string] => typeof e[1] === "string" && e[1] !== "",
    ),
  );
}

/**
 * The name kept for the computer with `fingerprint`, now the one every line
 * uses; null when none is kept or the store cannot be read, which is said.
 */
export async function loadKeptComputerName(
  fingerprint: string,
): Promise<string | null> {
  try {
    const name = (await names())[fingerprint] ?? null;
    keepDesktopName(name);
    return name;
  } catch (e) {
    console.error("hylla: the paired computer's name could not be read:", e);
    keepDesktopName(null);
    return null;
  }
}

/**
 * Asks the computer on the link that is up now for its name and keeps it.
 * Awaited before the app first draws, so the first screen names the computer.
 * A computer that does not answer is asked again on the next link.
 */
export async function learnComputerName(fingerprint: string): Promise<void> {
  const before = knownDesktopName();
  const said = await desktopName();
  if (said === null || said === before) return;
  try {
    const s = phoneStore();
    // Only this computer's: a name kept for an earlier pairing names nothing.
    await s.set(KEY, { [fingerprint]: said });
    await s.save();
  } catch (e) {
    console.error("hylla: the paired computer's name could not be kept:", e);
  }
}
