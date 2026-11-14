import { onPairingEnd } from "@/lib/remote/linkStatus";
import {
  desktopName,
  keepDesktopName,
  knownDesktopName,
} from "@/modules/terminal/lib/desktopName";
import { phoneStore } from "./phoneStore";
import { ALIVE_KEY, type AliveDeclaration, SETTING_WORDS } from "./reconnect";

/**
 * The paired computer's own name, kept on this device by its fingerprint
 * (DL-686 item 3). The lock screen and the first screen after a launch show
 * before any link is up, and the computer's name only comes over one, so it
 * is kept from the first time the computer said it.
 */
const KEY = "computer_names";

/** Counts the pairings that ended, so a late answer keeps no name. */
let pairingsEnded = 0;
onPairingEnd(() => {
  pairingsEnded += 1;
});

type Names = Record<string, string>;

async function names(): Promise<Names> {
  const kept = await phoneStore().get<unknown>(KEY);
  if (typeof kept !== "object" || kept === null) return {};
  // Read as `desktopName` reads the computer's own answer: blanks name
  // nothing, so a blank kept name is no name, never "on " and a gap.
  return Object.fromEntries(
    Object.entries(kept).flatMap(([fingerprint, name]) =>
      typeof name === "string" && name.trim() !== ""
        ? [[fingerprint, name.trim()]]
        : [],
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
 * {@link learnComputerName}, waited for before the app first draws, so the
 * first screen names the computer.
 *
 * A first screen must not stay connecting forever while its name request is
 * unanswered. With no name kept, an exhausted declared link-check bound
 * refuses setup so the phone can offer recovery. Without a usable declaration,
 * setup does not wait; the link's Unverified posture names the missing check.
 *
 * With a name kept, the screen already names the computer, so the newer name
 * is waited for only within `wait`: the declared time a link check may take
 * (`link.alive_check_ms`), the bound on any round trip the phone waits on.
 * Past it, or with no usable bound, the phone says so in its log and draws;
 * the name, once it comes, is learned and kept anyway, and every line showing
 * the computer takes it up then. True when the name was asked and answered in
 * time.
 */
export async function learnComputerNameWithin(
  fingerprint: string,
  wait: AliveDeclaration,
): Promise<boolean> {
  const firstName = knownDesktopName() === null;
  const learning = learnComputerName(fingerprint).then(() => true);
  if (!wait.ok) {
    console.error(
      `hylla: the app draws before the computer says its name, since ${wait.problem}; the name shows once it comes.`,
    );
    return false;
  }
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<false>((done) => {
    timer = setTimeout(() => done(false), wait.ms);
  });
  const answered = await Promise.race([learning, late]);
  clearTimeout(timer);
  if (!answered && firstName) {
    throw new Error(
      `The computer did not say its name within ${wait.ms} ms (${SETTING_WORDS[ALIVE_KEY]}).`,
    );
  }
  if (!answered) {
    console.error(
      `hylla: the computer did not say its name within ${wait.ms} ms (${SETTING_WORDS[ALIVE_KEY]}); the app draws without it, and the name shows once it comes.`,
    );
  }
  return answered;
}

/**
 * Every fingerprint a name is kept under, blank names too: a sign-out reads
 * them before the names go, to find what else this device kept of those
 * computers. Throws what the store throws.
 */
export async function keptComputerFingerprints(): Promise<string[]> {
  const kept = await phoneStore().get<unknown>(KEY);
  return typeof kept === "object" && kept !== null ? Object.keys(kept) : [];
}

/**
 * Deletes the kept name: it was the paired computer's, and goes with the
 * pairing. Throws what the store throws.
 */
export async function forgetKeptComputerName(): Promise<void> {
  const s = phoneStore();
  if (!(await s.has(KEY))) return;
  await s.delete(KEY);
  await s.save();
}

/**
 * Asks the computer on the link that is up now for its name and keeps it.
 * A computer that does not answer is asked again on the next link.
 */
export async function learnComputerName(fingerprint: string): Promise<void> {
  const pairing = pairingsEnded;
  const before = knownDesktopName();
  const said = await desktopName();
  // An answer that comes after its pairing ended names no computer paired.
  if (pairing !== pairingsEnded) return;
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
