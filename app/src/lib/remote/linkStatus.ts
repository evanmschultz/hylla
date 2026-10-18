/**
 * Whether the phone's sealed link to the desktop is up. Module scope because
 * the link outlives every client it is made of: a lock closes one socket and
 * the unlock dials another, and whatever was attached over the old one has to
 * learn that a new one is live without being remounted.
 */

import type { LinkAction, LinkTone } from "./LinkDot";

export type LinkStatus = "connecting" | "live" | "lost";

let current: LinkStatus = "connecting";
const listeners = new Set<(status: LinkStatus) => void>();

export function linkStatus(): LinkStatus {
  return current;
}

export function setLinkStatus(next: LinkStatus): void {
  if (next === current) return;
  current = next;
  for (const fn of [...listeners]) fn(next);
}

export function onLinkStatus(fn: (status: LinkStatus) => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/**
 * The phone's link as its sidebar shows it (DL-578 item 2): nothing is shown
 * over the screen while the link is up, so its state, its key and what can be
 * done with it, Pause and Forget, are in the sidebar. Said by the phone's boot,
 * which owns the link, and read by the sidebar inside the desktop's App.
 */
export type LinkPanel = {
  tone: LinkTone;
  label: string;
  detail: string[];
  actions: LinkAction[];
};

let panel: LinkPanel | null = null;
const panelListeners = new Set<() => void>();

export function linkPanel(): LinkPanel | null {
  return panel;
}

export function setLinkPanel(next: LinkPanel | null): void {
  if (next === panel) return;
  panel = next;
  for (const fn of [...panelListeners]) fn();
}

export function onLinkPanel(fn: () => void): () => void {
  panelListeners.add(fn);
  return () => {
    panelListeners.delete(fn);
  };
}

/**
 * Whether the phone's band saying the link stopped, with its one way back, is
 * on screen. Anything else that would say the link is down, or offer a way
 * back, stays quiet while it shows: the drop is said once, in one place.
 */
let bandShown = false;
const bandListeners = new Set<() => void>();

export function linkBandShown(): boolean {
  return bandShown;
}

export function setLinkBandShown(next: boolean): void {
  if (next === bandShown) return;
  bandShown = next;
  for (const fn of [...bandListeners]) fn();
}

export function onLinkBand(fn: () => void): () => void {
  bandListeners.add(fn);
  return () => {
    bandListeners.delete(fn);
  };
}

/**
 * Whether the computer removed this device. Then no dial brings the link
 * back, so nothing on screen may say it will: only pairing again does.
 */
let removed = false;
const removedListeners = new Set<() => void>();

export function linkRemoved(): boolean {
  return removed;
}

export function setLinkRemoved(next: boolean): void {
  if (next === removed) return;
  removed = next;
  for (const fn of [...removedListeners]) fn();
}

export function onLinkRemoved(fn: () => void): () => void {
  removedListeners.add(fn);
  return () => {
    removedListeners.delete(fn);
  };
}

const redialListeners = new Set<() => void>();

/**
 * A person asking for the link back, from wherever its absence is shown: a
 * terminal that says it is not live offers the way out beside the words. The
 * owner of the link decides what a dial is; nothing here dials.
 */
export function requestRedial(): void {
  for (const fn of [...redialListeners]) fn();
}

export function onRedialRequest(fn: () => void): () => void {
  redialListeners.add(fn);
  return () => {
    redialListeners.delete(fn);
  };
}

/**
 * What the link cost the reader, said where the link is: typing it held past
 * the declared wait, for one. Terminal text would outlive the link in the
 * scrollback and read as the shell's own output, so it goes here instead, and
 * stays until the reader dismisses it or the pairing ends (`endPairing`).
 *
 * One line per source, so a drop in one terminal never hides a drop in
 * another; a source's later line replaces its earlier one, since both say the
 * same thing about the same place. Two sources with the same words show one
 * line: the same sentence twice reads as two losses where there was one.
 */
const notices = new Map<string, string>();
// One array per change, so a reader subscribed through `useSyncExternalStore`
// sees a new snapshot exactly when the lines change and the same one otherwise.
let noticeLines: readonly string[] = [];
const noticeListeners = new Set<() => void>();

function noticesChanged(): void {
  noticeLines = [...new Set(notices.values())];
  for (const fn of [...noticeListeners]) fn();
}

export function linkNotices(): readonly string[] {
  return noticeLines;
}

export function sayLinkNotice(source: string, text: string): void {
  notices.delete(source);
  notices.set(source, text);
  noticesChanged();
}

/** Takes down one source's line, for a line that stops being true. */
export function clearLinkNotice(source: string): void {
  if (!notices.delete(source)) return;
  noticesChanged();
}

export function clearLinkNotices(): void {
  if (notices.size === 0) return;
  notices.clear();
  noticesChanged();
}

export function onLinkNotices(fn: () => void): () => void {
  noticeListeners.add(fn);
  return () => {
    noticeListeners.delete(fn);
  };
}

/**
 * What the reader did, reported back where the link is: a terminal they
 * closed, for one. It is no fault, so it is never said beside the notices of
 * what went wrong, nor taken down with them. One line per source, as there.
 */
const infos = new Map<string, string>();
let infoLines: readonly string[] = [];
const infoListeners = new Set<() => void>();

function infosChanged(): void {
  infoLines = [...new Set(infos.values())];
  for (const fn of [...infoListeners]) fn();
}

export function linkInfos(): readonly string[] {
  return infoLines;
}

export function sayLinkInfo(source: string, text: string): void {
  infos.delete(source);
  infos.set(source, text);
  infosChanged();
}

export function clearLinkInfos(): void {
  if (infos.size === 0) return;
  infos.clear();
  infosChanged();
}

export function onLinkInfos(fn: () => void): () => void {
  infoListeners.add(fn);
  return () => {
    infoListeners.delete(fn);
  };
}

/*
 * Notices and infos about ONE terminal (DL-685 item 5). Each names its
 * terminal, and each goes when the person moves to another one, so a line
 * about one terminal never stays over another. `over` is the screen a line
 * sits over: the tab on screen when it was said, or "next" for a line about
 * the tab on screen as it closes, whose screen is the one that follows.
 */
let screen: number | null = null;
const aboutTerminal = new Map<string, number | "next" | null>();

/**
 * The tab the person has on screen. A move to another one takes down every
 * line about a terminal said over the one they left.
 */
export function setTerminalOnScreen(tab: number | null): void {
  if (tab === screen) return;
  screen = tab;
  let notice = false;
  let info = false;
  for (const [source, over] of [...aboutTerminal]) {
    if (over === "next") {
      aboutTerminal.set(source, tab);
      continue;
    }
    if (over === tab) continue;
    aboutTerminal.delete(source);
    notice = notices.delete(source) || notice;
    info = infos.delete(source) || info;
  }
  if (notice) noticesChanged();
  if (info) infosChanged();
}

function overFor(tab: number | null, closing: boolean): number | "next" | null {
  return closing && tab !== null && tab === screen ? "next" : screen;
}

/**
 * A notice about terminal tab `tab`, which must name that terminal; null
 * where the sayer knows only the terminal, never its tab. `closing`: the tab
 * is going now, so if it is on screen the line sits over the next.
 */
export function sayTerminalNotice(
  source: string,
  text: string,
  tab: number | null,
  closing = false,
): void {
  aboutTerminal.set(source, overFor(tab, closing));
  sayLinkNotice(source, text);
}

/** {@link sayTerminalNotice} for what the person did: no fault. */
export function sayTerminalInfo(
  source: string,
  text: string,
  tab: number | null,
  closing = false,
): void {
  aboutTerminal.set(source, overFor(tab, closing));
  sayLinkInfo(source, text);
}

const pairingEndListeners = new Set<() => void>();

/**
 * The pinned desktop is gone: forgotten, or replaced by a new pairing.
 * Everything attached under it ends first, so no timer it armed can post a
 * line after the lines are cleared, and nothing it queued can reach the next
 * desktop's terminal of the same number. Call it only once the native side
 * has confirmed the change: a forget that failed leaves the old pairing, and
 * what it lost, in place.
 */
export function endPairing(): void {
  for (const fn of [...pairingEndListeners]) fn();
  clearLinkNotices();
  clearLinkInfos();
}

export function onPairingEnd(fn: () => void): () => void {
  pairingEndListeners.add(fn);
  return () => {
    pairingEndListeners.delete(fn);
  };
}
