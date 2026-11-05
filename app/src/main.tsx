import "@xterm/xterm/css/xterm.css";
import "./styles/globals.css";

import { startDeviceDrafts } from "@/lib/fieldDraft";
import { createHyllaClient } from "@/lib/hylla";
import { installPageMenuGuard } from "@/lib/pageMenuGuard";
import { hearOpenedElsewhere } from "@/modules/terminal/lib/openedElsewhere";
import {
  detachForReload,
  sayShellsUnread,
  sayTerminalServiceNotice,
} from "@/modules/terminal/lib/reattach";
import { getCurrentWindow } from "@tauri-apps/api/window";
import ReactDOM from "react-dom/client";
import App from "./app/App";
import { initLaunchDir } from "./lib/launchDir";
import { USE_CUSTOM_WINDOW_CONTROLS } from "./lib/platform";
import { isPhoneBuild } from "./modules/settings/settingsSheet";
import { initWorkbench } from "./modules/workbench/store";

if (USE_CUSTOM_WINDOW_CONTROLS) {
  document.documentElement.dataset.chrome = "borderless";
}

// Render-instrumentation overlay, opt-in: `VITE_REACT_SCAN=true pnpm dev`.
// Dev-only dynamic import so it never reaches the production bundle.
if (import.meta.env.DEV && import.meta.env.VITE_REACT_SCAN === "true") {
  const { scan } = await import("react-scan");
  scan({ enabled: true });
}

installPageMenuGuard(document);

// Every box's kept words, loaded from the recovery store while the page
// starts; no box takes typing until its own load has answered.
startDeviceDrafts(createHyllaClient());

// Before the shells are counted below: a terminal a phone starts after this
// is heard and given a tab, one started before it is counted with the rest.
if (!isPhoneBuild()) await hearOpenedElsewhere();

// Before any tab spawns: a reload's shells are detached here and claimed once
// the workspace restores. On failure the restore changes no saved tab and
// says so (DL-661 item 3). The phone holds no desktop shells to ask about.
if (!isPhoneBuild()) {
  await detachForReload().catch((e: unknown) =>
    console.error("[hylla] reading the desktop's shells on load failed:", e),
  );
}

// Seed before first paint so default tab mounts at target cwd (no flicker).
await initLaunchDir();

// The saved layout, before first paint, so the shell never snaps into it. The
// phone has no desktop layout to keep.
await initWorkbench({ persist: !isPhoneBuild() });

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <App />,
);

// After the render, so the toast has somewhere to show. The phone holds no
// desktop terminals.
if (!isPhoneBuild()) {
  sayShellsUnread();
  void sayTerminalServiceNotice().catch((e: unknown) =>
    console.error("[hylla] reading the terminal service notice failed:", e),
  );
}

// Window starts hidden (per tauri.conf.json) so users never see a transparent
// shadow-only frame before React paints. Use setTimeout — rAF is throttled
// while the window is hidden and would never fire.
const showWindow = () => {
  getCurrentWindow()
    .show()
    .catch((e) => console.error("window.show failed:", e));
};
setTimeout(showWindow, 50);
// Safety net: if the first show somehow fails to take effect, force again.
setTimeout(showWindow, 500);
