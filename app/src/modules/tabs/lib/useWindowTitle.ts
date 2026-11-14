import { findLeafCwd } from "@/modules/terminal/lib/panes";
import { getName } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import type { Tab } from "./useTabs";

function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : "/";
}

/** Label of the focused tab — for terminals, the active pane's folder. */
function tabLabel(tab: Tab | undefined): string {
  if (!tab) return "";
  if (tab.kind === "terminal") {
    const cwd = findLeafCwd(tab.paneTree, tab.activeLeafId) ?? tab.cwd;
    return cwd ? basename(cwd) : tab.title;
  }
  return tab.title;
}

/**
 * Drives the OS window title from the focused tab + project folder, the way
 * Spotify shows the current track instead of just the app name. Without this
 * the window keeps the build-time default ("Tauri App" on Linux).
 *
 * Format: `<project> — <tab>` (e.g. `hylla — src`), collapsing to just the
 * project when the focused terminal sits at the project root. Falls back to the
 * running build's productName (so a test build reads its own name) when there's
 * nothing to show; until that resolves the title is left untouched.
 */
export function useWindowTitle(
  activeTab: Tab | undefined,
  explorerRoot: string | null,
): void {
  const project = explorerRoot ? basename(explorerRoot) : "";
  const label = tabLabel(activeTab);
  const [appName, setAppName] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    void getName().then((name) => {
      if (live) setAppName(name);
    });
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    let title: string | null;
    if (project && label && label !== project) title = `${project} — ${label}`;
    else title = project || label || appName;
    if (title === null) return;

    document.title = title;
    void getCurrentWindow()
      .setTitle(title)
      .catch(() => {});
  }, [project, label, appName]);
}
