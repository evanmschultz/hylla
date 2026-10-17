/**
 * Files the editor reads by something other than their path on this device.
 *
 * A file a board card links lives on the desktop, and the phone has no path
 * to it. Its bytes come by the card's attachment id, over the same client on
 * both devices: the desktop reads them itself, the phone over the link. So a
 * picture or a PDF opened from a card shows the same way on both (DL-456).
 *
 * Held for this session only: a function does not outlive a relaunch, and a
 * file restored without one says how to open it again. Opening it from its
 * card again links it, and a view already showing that file reads it then.
 */

import type { KanbanAttachment } from "@/lib/hylla";
import { type ReactNode, useSyncExternalStore } from "react";

/**
 * The card a file was opened from on the phone, so its view turns between
 * the card's files (DL-662). Held only while that card is open.
 */
export interface CardFiles {
  /** This file, as the card holds it. */
  attachment: KanbanAttachment;
  /** The card's files, in the order the card lists them. */
  files: readonly KanbanAttachment[];
  /**
   * Reached by turning from another of the card's files, not from the card:
   * it takes that file's place, and back from it is the card.
   */
  turned: boolean;
  /**
   * The name of the control the turn here was made with, which takes focus
   * as this file shows: the file turned from is hidden, and focus with it.
   */
  focus?: string;
  /**
   * Opens another of the card's files as a tap on it does; `focus` names the
   * control the turn was made with, carried to that file only if it opens.
   * Settles once that open is over: the file shown, declined, refused, or
   * replaced by a later turn. A turn waits on the desktop, so until then the
   * view says where it is going, and a further turn steps on from there.
   */
  open: (
    a: KanbanAttachment,
    from: HTMLElement,
    focus?: string,
  ) => Promise<void> | void;
  /**
   * Ends a turn made from this file that still waits, opening nothing: the
   * person left the file, and its late answer must not open a file over
   * where they went. A turn already over, or made from another file, is
   * left as it is.
   */
  stop: () => void;
  /** Opens Apple's markup on this file; absent where it cannot be marked up. */
  markUp?: () => void;
  /** What the card says about a markup under way, shown with the file. */
  status?: () => ReactNode;
}

/** Where one file's bytes come from. */
export interface LinkedFile {
  /** The file's media type, as recorded when it was linked. */
  mediaType: string;
  /** The file's bytes, read afresh each time. */
  read(): Promise<ArrayBuffer>;
  /**
   * The card's attachment it is, where it is read by that id: kept with the
   * tab, so a relaunch reads it again by the same id.
   */
  attachment?: KanbanAttachment;
  /** The card it was opened from on the phone, while that card is open. */
  card?: CardFiles;
  /**
   * The id of the card it was opened from on the phone, kept with the tab:
   * a relaunch opens that card again under the file, so the file turns
   * through its files again and back from it is that card.
   */
  cardId?: string;
}

const linked = new Map<string, LinkedFile>();
const listeners = new Set<() => void>();

/** The editor reads the file at `path` through `file` from now on. */
export function linkFile(path: string, file: LinkedFile): void {
  linked.set(path, file);
  for (const tell of listeners) tell();
}

/** How the file at `path` is read, if not from this device's disk. */
export function linkedFile(path: string): LinkedFile | undefined {
  return linked.get(path);
}

function subscribe(tell: () => void): () => void {
  listeners.add(tell);
  return () => listeners.delete(tell);
}

/** `linkedFile(path)`, rendered again whenever a file is linked. */
export function useLinkedFile(path: string): LinkedFile | undefined {
  return useSyncExternalStore(subscribe, () => linked.get(path));
}

/** The files linked to the card `cardId` by its id, with their paths. */
export function filesOfCard(cardId: string): [string, LinkedFile][] {
  return [...linked].filter(([, l]) => l.cardId === cardId);
}

// The card a file shown without it asked for: one slot, the newest ask wins.
let asked: string | null = null;

/** Asks the board to open the card `cardId`, under the file shown. */
export function askForCard(cardId: string): void {
  asked = cardId;
  for (const tell of listeners) tell();
}

/** The card asked for and not yet opened. */
export function askedCard(): string | null {
  return asked;
}

/** The board took the ask: opened the card, or found it could not. */
export function settleAskedCard(cardId: string): void {
  if (asked !== cardId) return;
  asked = null;
  for (const tell of listeners) tell();
}

/** `askedCard()`, rendered again whenever it changes. */
export function useAskedCard(): string | null {
  return useSyncExternalStore(subscribe, askedCard);
}

/** Forgets every link and ask; for tests, which share one module. */
export function forgetLinkedFiles(): void {
  linked.clear();
  asked = null;
  for (const tell of listeners) tell();
}
