import "../../../styles/globals.css";

import ReactDOM from "react-dom/client";
import { GraphSpike } from "./GraphSpike";

/**
 * Dev-only entry for the GraphView spike. Reached via `/spike.html?n=10000`.
 *
 * WHY a separate HTML entry (terax's "route" idiom — cf. settings.html): it
 * bypasses main.tsx's Tauri bootstrap (pty_close_all / launchDir) so the spike
 * runs in a plain browser under Playwright, AND stays OUT of the production
 * build input (vite.config rolldownOptions) => zero prod-bundle impact.
 *
 * NOTE: intentionally NOT wrapped in <StrictMode> here — the FA2 worker/probe
 * lifecycle is strict-safe (see useFa2Layout), but the spike measures a single
 * clean mount; double-mount would double-run the probe and skew fps timing.
 */
const params = new URLSearchParams(window.location.search);
const n = Number(params.get("n") ?? "10000");
const engine =
  /webkit/i.test(navigator.userAgent) && !/chrome/i.test(navigator.userAgent)
    ? "webkit"
    : "chromium";

ReactDOM.createRoot(
  document.getElementById("spike-root") as HTMLElement,
).render(
  <GraphSpike n={Number.isFinite(n) && n > 0 ? n : 10000} engine={engine} />,
);
