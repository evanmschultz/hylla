import { invoke } from "@tauri-apps/api/core";
import type { AgentSource, NotificationKind } from "./types";

/**
 * This page, named in every notice it keeps. Only the page that wrote a
 * notice can trust its tab and pane numbers: they restart when a page loads,
 * and the phone's are its own.
 */
export const PAGE_ORIGIN: string = crypto.randomUUID();

/** `BELL_CHANGED_EVENT` in `src-tauri/src/bell.rs`. */
export const BELL_CHANGED_EVENT = "hylla:bell-changed";

/** A notice to keep — mirror of `bell::BellAdd`. */
export type BellAdd = {
  id: string;
  source: AgentSource;
  agent: string;
  kind: NotificationKind;
  tabId: number;
  leafId: number;
  session: number | null;
  title: string | null;
  questionId: string | null;
  origin: string;
  read: boolean;
};

/** One kept notice — mirror of `bell::BellNotice`. */
export type BellNotice = Omit<BellAdd, "origin"> & {
  origin: string | null;
  shellPid: number | null;
  /** RFC 3339 in UTC. */
  at: string;
};

export function bellList(): Promise<BellNotice[]> {
  return invoke<BellNotice[]>("hylla_bell_list");
}

export function bellAdd(notice: BellAdd): Promise<BellNotice> {
  return invoke<BellNotice>("hylla_bell_add", { notice });
}

export function bellRead(ids: string[]): Promise<number> {
  return invoke<number>("hylla_bell_read", { ids });
}

export function bellClear(ids: string[]): Promise<number> {
  return invoke<number>("hylla_bell_clear", { ids });
}
