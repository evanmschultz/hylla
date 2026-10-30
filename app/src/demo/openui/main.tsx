import "../../styles/globals.css";

import { installDemoIpc } from "./ipc";
import { readScene } from "./scene";

/**
 * DEMO-only route for the navigation demo. Served by `vite dev` alone:
 * `openui-demo.html` is not a build input, so no shipped bundle holds it.
 *
 * The IPC mock goes in before any app module loads, since some ask the
 * desktop as they import; the app's modules then load after it. Type sizes
 * are set here because the General settings that write them do not run on
 * this page. The theme is the shipped default, following the system; the
 * capture asks for dark, as the developer's own screenshot is.
 */

const scene = readScene(window.location.search);
installDemoIpc(scene.shot.selection, scene.shot.cardOpen ?? false);

const root = document.documentElement;
const TYPE: Record<string, Record<string, string>> = {
  desktop: {
    "--fs-small": "0.75rem",
    "--fs-body": "0.8125rem",
    "--fs-label": "0.8125rem",
    "--fs-section": "0.9375rem",
    "--fs-panel": "1.0625rem",
    "--lh-small": "1.0625rem",
    "--lh-body": "1.25rem",
    "--lh-label": "1.25rem",
    "--lh-section": "1.375rem",
    "--lh-panel": "1.5rem",
  },
  touch: {
    "--fs-small": "0.8125rem",
    "--fs-body": "0.9375rem",
    "--fs-label": "0.9375rem",
    "--fs-section": "1.0625rem",
    "--fs-panel": "1.1875rem",
    "--lh-small": "1.125rem",
    "--lh-body": "1.375rem",
    "--lh-label": "1.375rem",
    "--lh-section": "1.5rem",
    "--lh-panel": "1.625rem",
  },
};
for (const [name, value] of Object.entries(
  TYPE[scene.device === "desktop" ? "desktop" : "touch"],
)) {
  root.style.setProperty(name, value);
}
root.style.setProperty("--app-zoom", "1");

const [{ default: ReactDOM }, { OpenUiDemo, SAFE }, { seedHelper }] =
  await Promise.all([
    import("react-dom/client"),
    import("./OpenUiDemo"),
    import("./helper"),
  ]);
seedHelper();
const [top, right, bottom, left] = SAFE[`${scene.device}-${scene.orient}`] ?? [
  0, 0, 0, 0,
];
root.style.setProperty("--safe-top", `${top}px`);
root.style.setProperty("--safe-right", `${right}px`);
root.style.setProperty("--safe-bottom", `${bottom}px`);
root.style.setProperty("--safe-left", `${left}px`);
const mount = document.getElementById("openui-demo-root");
if (!mount) throw new Error("DEMO: #openui-demo-root is missing");
ReactDOM.createRoot(mount).render(<OpenUiDemo scene={scene} />);
