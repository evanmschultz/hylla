import { isTauriRuntime } from "@/lib/hylla/transport";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { FeatureKind } from "./useTabs";

const WINDOW_TITLE: Record<FeatureKind, string> = {
  graph: "Hylla Graph",
  kanban: "Hylla Kanban",
};

/**
 * The phone opens the feature as an in-app tab: every window call there
 * crosses the link, so a WebviewWindow would open on the DESKTOP where the
 * phone user cannot see it.
 *
 * A plain browser — the devserver build, and the only one Playwright can drive — has no
 * WebviewWindow to construct, so it takes the tab too. Without that arm the feature is
 * unreachable there rather than merely unwindowed.
 */
export async function openFeature(
  kind: FeatureKind,
  openTab: (kind: FeatureKind) => void,
): Promise<void> {
  if (isPhoneBuild() || !isTauriRuntime()) {
    openTab(kind);
    return;
  }
  const existing = await WebviewWindow.getByLabel(kind);
  if (existing) {
    await existing.setFocus();
    return;
  }
  const win = new WebviewWindow(kind, {
    url: `${kind}.html`,
    title: WINDOW_TITLE[kind],
  });
  await new Promise<void>((resolve, reject) => {
    void win.once("tauri://created", () => resolve());
    void win.once<unknown>("tauri://error", (e) =>
      reject(
        new Error(`could not open the ${kind} window: ${String(e.payload)}`),
      ),
    );
  });
}
