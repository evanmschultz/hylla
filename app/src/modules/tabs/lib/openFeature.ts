import { isCompactViewport } from "@/modules/settings/settingsSheet";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { FeatureKind } from "./useTabs";

const WINDOW_TITLE: Record<FeatureKind, string> = {
  graph: "Hylla Graph",
  kanban: "Hylla Kanban",
};

/**
 * Compact and phone open the feature as an in-app tab. On the phone every
 * window call crosses the link, so a WebviewWindow would open on the DESKTOP
 * where the phone user cannot see it.
 */
export async function openFeature(
  kind: FeatureKind,
  openTab: (kind: FeatureKind) => void,
): Promise<void> {
  if (isCompactViewport()) {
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
