/**
 * Handwriting with Apple Pencil (DL-692): an ability any text host can offer,
 * never a card feature. The person writes on the plugin's ink pad and presses
 * Convert; Apple's Vision reads it on the device, and the text lands in the
 * host as if typed, for the person to check and edit before anything is sent.
 *
 * A host is anything that can put text at its caret and take a file: the card
 * composer, a Markdown file's editor, the terminal's compose box. The ability
 * never reaches past {@link InkTarget}, so it cannot send.
 *
 * iPad only (DL-692 item 2, DL-693): the desktop and the iPhone never offer it,
 * and never ask the plugin.
 */

import { deviceKind } from "@/lib/deviceKind";
import type { HyllaClient } from "@/lib/hylla";
import { sha256Hex } from "@/lib/remote/rpcClient";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { invoke } from "@tauri-apps/api/core";

/** The plugin commands; phone-local in `mobile/ipc/routes.ts`. */
export const INK_AVAILABLE = "plugin:hylla-markup|ink_available";
export const INK_WRITE = "plugin:hylla-markup|ink_write";
export const INK_READ = "plugin:hylla-markup|ink_read";
export const INK_DISCARD = "plugin:hylla-markup|ink_discard";

/** Where converted handwriting goes. */
export interface InkTarget {
  /** Puts `text` at the caret, replacing any selection, as if typed. */
  insert(text: string): void;
  /** Attaches the file at `path`, a picture the phone holds. */
  addFile(path: string): void;
  /**
   * Called at the press, before anything is awaited: a read crossing the link
   * and the sheet itself can both take the selection the text must replace.
   */
  saveCaret?(): void;
}

export interface InkRunOptions {
  /**
   * Where the pad's "Keep handwriting" switch starts. Off unless the host's
   * declared setting says otherwise (DL-692 item 4).
   */
  keepInk?: boolean;
  /**
   * Whether the host can take a picture at all. Off unless it says so, and with
   * it off no keep is asked for, as nothing could take what was kept.
   */
  takesFiles?: boolean;
}

export type InkOutcome =
  | { kind: "inserted"; text: string; inkPath?: string }
  /** The person closed the pad: nothing changed, and nothing to say. */
  | { kind: "cancelled" };

/** The plugin, or this ability, refused; `message` is for the person. */
export class InkRefused extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "InkRefused";
    this.code = code;
  }
}

/** One ability a host may offer beside its text box. */
export interface TextAbility {
  readonly id: string;
  /** Whether this device offers it; false is never an error. */
  available(): Promise<boolean>;
  run(target: InkTarget, options?: InkRunOptions): Promise<InkOutcome>;
}

function onIpad(): boolean {
  return isPhoneBuild() && deviceKind() === "iPad";
}

/** The plugin's `{ code, message }`, or the error as it came. */
function refusal(e: unknown): InkRefused {
  const r = e as { code?: unknown; message?: unknown } | null;
  if (typeof r?.code === "string" && typeof r.message === "string") {
    return new InkRefused(r.code, r.message);
  }
  return new InkRefused(
    "failed",
    `The ink pad failed: ${e instanceof Error ? e.message : String(e)}`,
  );
}

interface Written {
  text: string;
  inkPath?: string;
}

function isWritten(v: unknown): v is Written {
  const w = v as Written | null;
  return (
    typeof w?.text === "string" &&
    (w.inkPath === undefined ||
      w.inkPath === null ||
      typeof w.inkPath === "string")
  );
}

export const handwriting: TextAbility = {
  id: "handwriting",

  async available() {
    if (!onIpad()) return false;
    try {
      return (await invoke<boolean>(INK_AVAILABLE)) === true;
    } catch (e) {
      throw refusal(e);
    }
  },

  async run(target, options = {}) {
    if (!onIpad()) {
      throw new InkRefused("notHere", "Handwriting opens on an iPad only.");
    }
    const takesFiles = options.takesFiles ?? false;
    const keepInk = takesFiles && (options.keepInk ?? false);
    let answer: unknown;
    try {
      answer = await invoke(INK_WRITE, { keepInk, takesFiles });
    } catch (e) {
      const refused = refusal(e);
      if (refused.code === "cancelled") return { kind: "cancelled" };
      throw refused;
    }
    if (!isWritten(answer)) {
      throw new InkRefused(
        "badAnswer",
        `The ink pad answered something Hylla cannot read: ${JSON.stringify(answer)}`,
      );
    }
    // The pad's switch is the person's last word on keeping the ink, so a
    // picture comes back exactly when it was on at Convert.
    const inkPath = answer.inkPath ?? undefined;
    target.insert(answer.text);
    if (inkPath !== undefined) target.addFile(inkPath);
    return inkPath === undefined
      ? { kind: "inserted", text: answer.text }
      : { kind: "inserted", text: answer.text, inkPath };
  },
};

/**
 * Where a host's keep switch starts, as the desktop's settings declare it. No
 * default stands in: a setting the client refuses rejects, so the pad never
 * opens on a guess (DL-692 item 4).
 */
export async function readKeepInk(
  client: Pick<HyllaClient, "handwritingSettings">,
): Promise<boolean> {
  return (await client.handwritingSettings()).keep_ink;
}

/** A kept picture as read from the iPad, with the hash a save must answer. */
export interface KeptInkBytes {
  blob: Blob;
  sha256: string;
}

/**
 * The bytes of a kept picture, hashed here, as this hash is what later lets the
 * iPad's copy go: it must be of the bytes that were really read.
 */
export async function readKeptInk(path: string): Promise<KeptInkBytes> {
  let answer: unknown;
  try {
    answer = await invoke(INK_READ, { path });
  } catch (e) {
    throw refusal(e);
  }
  if (!(answer instanceof ArrayBuffer)) {
    throw new InkRefused(
      "badAnswer",
      "The iPad answered something Hylla cannot read as a picture.",
    );
  }
  try {
    return {
      blob: new Blob([answer], { type: "image/png" }),
      sha256: await sha256Hex(new Uint8Array(answer)),
    };
  } catch (e) {
    throw new InkRefused(
      "noHash",
      `Hylla could not check the picture: ${e instanceof Error ? e.message : String(e)}`,
    );
  }
}

/** Deletes the iPad's copy; the caller has already seen the desktop's hash match. */
export async function discardKeptInk(path: string): Promise<void> {
  try {
    await invoke(INK_DISCARD, { path });
  } catch (e) {
    throw refusal(e);
  }
}

/**
 * The name a kept picture is saved under. Nothing else tells two pictures
 * apart, and a retry keeps one name so the desktop can know it for the same file.
 */
export function handwritingName(now: Date = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `Handwriting ${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())} ${pad(now.getHours())}.${pad(now.getMinutes())}.${pad(now.getSeconds())}.png`;
}
