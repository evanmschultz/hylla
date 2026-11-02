import { act, fireEvent, within } from "@testing-library/react";
import { vi } from "vitest";
import { INK_AVAILABLE, INK_DISCARD, INK_READ, INK_WRITE } from "./handwriting";

/**
 * The iPad's side of a kept handwriting picture, for any host whose box takes
 * files: the ink plugin and the handwriting setting, answered at the Tauri
 * boundary beside the test's desktop. The host, its Composer and Hylla's own
 * client run for real.
 */

/** One command's answer, as the test's desktop takes it. */
type Answer = (args: Record<string, unknown>) => unknown;

const PNG_HEADER = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/** The bytes the pad's kept file serves: a PNG, as the desktop checks. */
export const KEPT_PNG = Uint8Array.from([...PNG_HEADER, 1, 2, 3]);

/** This device as the iPad build: the only one that offers handwriting. */
export function onAnIpad(): void {
  vi.stubEnv("MODE", "mobile");
  vi.stubGlobal(
    "navigator",
    Object.create(window.navigator, {
      platform: { value: "iPad" },
      maxTouchPoints: { value: 5 },
    }),
  );
}

let pictures = 0;

/**
 * A path no other picture in this file has. The iPad's copy is known by its
 * path from attach to landing, so one test's leftover copy must never be
 * taken for the next test's.
 */
export function freshInkPath(test: string): string {
  pictures += 1;
  return `/data/ink/${test}-${pictures}.png`;
}

export interface KeptInkPad {
  /** The kept picture each pen press returns, in order; the last repeats. */
  pictures: readonly string[];
  read?: Answer;
  discard?: Answer;
  /**
   * Where each delete is written as it reaches the plugin, beside the host's
   * own steps, so a test can say which came first.
   */
  order?: string[];
}

/** The plugin's and the setting's answers, to spread into `desktop(...)`. */
export function keptInkAnswers({
  pictures: kept,
  read = () => KEPT_PNG.slice().buffer,
  discard = () => null,
  order,
}: KeptInkPad): Record<string, Answer> {
  let presses = 0;
  return {
    [INK_AVAILABLE]: () => true,
    [INK_WRITE]: () => {
      const inkPath = kept[Math.min(presses, kept.length - 1)];
      presses += 1;
      return { text: "written", inkPath };
    },
    [INK_READ]: read,
    [INK_DISCARD]: (args) => {
      order?.push(`discard ${String(args.path)}`);
      return discard(args);
    },
    hylla_handwriting_settings: () => ({ keep_ink: true }),
  };
}

/** Presses the box's pen; the pad answers at once with words and a picture. */
export async function writeByHand(box: HTMLElement): Promise<void> {
  fireEvent.click(
    await within(box).findByRole("button", { name: /write by hand/i }),
  );
}

/** The attached picture's own "Do not send" button, once it is in the list. */
export async function attachedPicture(
  box: HTMLElement,
  filesTestId: string,
): Promise<HTMLElement> {
  const list = await within(box).findByTestId(filesTestId);
  return within(list).getByRole("button", {
    name: /^Do not send Handwriting .*\.png$/,
  });
}

/**
 * Long enough for a delete that comes late to reach the plugin: the box
 * hashes the bytes before it attaches them.
 */
export async function longEnoughToHash(): Promise<void> {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 250));
  });
}

/** An answer the test gives once the host has had its chance to go wrong. */
export function later<T = void>() {
  let resolve: (value: T) => void = () => {};
  const promise = new Promise<T>((yes) => {
    resolve = yes;
  });
  return { promise, resolve };
}
