import type { Tab } from "@/modules/tabs";

/** What the window shows: its tabs, the active tab and the space he is in. */
export type Shown = {
  tabs: Tab[];
  activeId: number;
  activeSpaceId: string;
};

/**
 * Whether the person is looking at tab `tabId`, and at its pane `leafId` when
 * one is named: the window shows that tab in the space he is in, and the pane
 * is the tab's focused one. Any doubt reads as not looking, so nothing that
 * waits on him goes unseen.
 */
export function lookingAt(
  shown: Shown,
  tabId: number,
  leafId?: number,
): boolean {
  if (shown.activeId !== tabId) return false;
  const tab = shown.tabs.find((t) => t.id === tabId);
  if (!tab || tab.spaceId !== shown.activeSpaceId) return false;
  if (leafId === undefined) return true;
  return tab.kind === "terminal" && tab.activeLeafId === leafId;
}
